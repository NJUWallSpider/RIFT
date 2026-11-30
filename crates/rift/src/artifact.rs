use anyhow::{Context, Result, ensure};
use rift_core::{ArtifactId, solution::Solution};
use std::{
    fs::{self, File, Permissions},
    io::{self, BufWriter, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use tempfile::NamedTempFile;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Copy)]
pub enum ArtifactKind {
    Solution,
    Evidence,
}

pub struct ArtifactStore {
    solutions: PathBuf,
    evidence: PathBuf,
    used: AtomicU64,
    limit: u64,
}

impl ArtifactStore {
    pub fn new(root: &Path, limit: u64) -> Result<Self> {
        let solutions = root.join("solutions");
        let evidence = root.join("evidence");
        for dir in [&solutions, &evidence] {
            fs::DirBuilder::new().mode(0o700).create(dir)?;
        }
        Ok(Self {
            solutions,
            evidence,
            used: AtomicU64::new(0),
            limit,
        })
    }

    fn directory(&self, kind: ArtifactKind) -> &Path {
        match kind {
            ArtifactKind::Solution => &self.solutions,
            ArtifactKind::Evidence => &self.evidence,
        }
    }

    pub fn path(&self, kind: ArtifactKind, id: ArtifactId) -> PathBuf {
        let name = match kind {
            ArtifactKind::Solution => format!("{id}.json"),
            ArtifactKind::Evidence => id.to_string(),
        };
        self.directory(kind).join(name)
    }

    pub async fn receive(
        &self,
        kind: ArtifactKind,
        bytes: u64,
        reader: &mut (impl AsyncRead + Unpin),
    ) -> Result<ArtifactId> {
        let mut reservation = Reservation::new(self);
        reservation.grow(bytes)?;
        let file = NamedTempFile::new_in(self.directory(kind))?;
        let mut writer = tokio::fs::File::from_std(file.reopen()?);
        let mut hash = blake3::Hasher::new();
        let mut remaining = bytes;
        let mut buffer = vec![0_u8; 64 * 1024];
        while remaining != 0 {
            let count = remaining.min(buffer.len() as u64) as usize;
            let count = reader.read(&mut buffer[..count]).await?;
            ensure!(count > 0, "artifact ended before its declared size");
            hash.update(&buffer[..count]);
            writer.write_all(&buffer[..count]).await?;
            remaining -= count as u64;
        }
        writer.flush().await?;
        writer.sync_data().await?;
        let id = ArtifactId(hash.finalize());
        self.install(file, kind, id, reservation)?;
        Ok(id)
    }

    pub fn store_checked(&self, solution: Solution) -> Result<ArtifactId> {
        let file = NamedTempFile::new_in(&self.solutions)?;
        let writer = HashingWriter {
            file: file.as_file(),
            hash: blake3::Hasher::new(),
            reservation: Reservation::new(self),
        };
        let mut buffer = BufWriter::with_capacity(64 * 1024, writer);
        serde_json::to_writer(&mut buffer, &solution)?;
        buffer.flush()?;
        let HashingWriter {
            hash, reservation, ..
        } = buffer
            .into_inner()
            .map_err(std::io::IntoInnerError::into_error)?;
        let id = ArtifactId(hash.finalize());
        file.as_file().sync_data()?;
        self.install(file, ArtifactKind::Solution, id, reservation)?;
        Ok(id)
    }

    fn install(
        &self,
        file: NamedTempFile,
        kind: ArtifactKind,
        id: ArtifactId,
        mut reservation: Reservation<'_>,
    ) -> Result<()> {
        file.as_file()
            .set_permissions(Permissions::from_mode(0o400))?;
        match file.persist_noclobber(self.path(kind, id)) {
            Ok(_) => reservation.bytes = 0,
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).context("commit immutable artifact"),
        }
        Ok(())
    }

    pub fn publish_best(&self, id: ArtifactId) -> Result<()> {
        fs::hard_link(
            self.path(ArtifactKind::Solution, id),
            self.solutions.join("best.json"),
        )
        .context("publish verified best solution")
    }
}

struct Reservation<'a> {
    store: &'a ArtifactStore,
    bytes: u64,
}

impl<'a> Reservation<'a> {
    fn new(store: &'a ArtifactStore) -> Self {
        Self { store, bytes: 0 }
    }

    fn grow(&mut self, bytes: u64) -> io::Result<()> {
        self.store
            .used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes)
                    .filter(|&total| total <= self.store.limit)
            })
            .map_err(|_| io::Error::other("artifact exceeds the remaining session disk budget"))?;
        self.bytes += bytes;
        Ok(())
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.store.used.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

struct HashingWriter<'file, 'store> {
    file: &'file File,
    hash: blake3::Hasher,
    reservation: Reservation<'store>,
}

impl Write for HashingWriter<'_, '_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.reservation.grow(buffer.len() as u64)?;
        self.file.write_all(buffer)?;
        self.hash.update(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
