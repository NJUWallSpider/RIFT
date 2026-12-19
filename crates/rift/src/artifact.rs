use anyhow::{Context, Result, ensure};
use rift_core::{ArtifactId, miplib::CheckedSolution};
use std::{
    fs::{self, File, Permissions},
    io::{self, BufWriter, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Copy)]
pub enum ArtifactKind {
    Solution,
    Proof,
    ModelSource,
    SolverInput,
}

pub struct ArtifactStore {
    solutions: PathBuf,
    proofs: PathBuf,
    sources: PathBuf,
    inputs: PathBuf,
}

impl ArtifactStore {
    pub fn new(root: &Path) -> Result<Self> {
        let solutions = root.join("solutions");
        let proofs = root.join("proofs");
        let sources = root.join("model-sources");
        let inputs = root.join("solver-inputs");
        for dir in [&solutions, &proofs, &sources, &inputs] {
            fs::DirBuilder::new().mode(0o700).create(dir)?;
        }
        Ok(Self {
            solutions,
            proofs,
            sources,
            inputs,
        })
    }

    pub(crate) fn directory(&self, kind: ArtifactKind) -> &Path {
        match kind {
            ArtifactKind::Solution => &self.solutions,
            ArtifactKind::Proof => &self.proofs,
            ArtifactKind::ModelSource => &self.sources,
            ArtifactKind::SolverInput => &self.inputs,
        }
    }

    pub fn path(&self, kind: ArtifactKind, id: ArtifactId) -> PathBuf {
        let name = match kind {
            ArtifactKind::Solution => format!("{id}.sol"),
            ArtifactKind::Proof | ArtifactKind::SolverInput => format!("{id}.bin"),
            ArtifactKind::ModelSource => format!("{id}.jsonl"),
        };
        self.directory(kind).join(name)
    }

    pub async fn receive(
        &self,
        kind: ArtifactKind,
        bytes: u64,
        reader: &mut (impl AsyncRead + Unpin),
    ) -> Result<ArtifactId> {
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
        self.install(file, kind, id)?;
        Ok(id)
    }

    pub fn store_checked(
        &self,
        solution: &CheckedSolution,
        interrupted: impl FnMut() -> bool,
    ) -> Result<ArtifactId> {
        let file = NamedTempFile::new_in(&self.solutions)?;
        let writer = HashingWriter {
            file: file.as_file(),
            hash: blake3::Hasher::new(),
        };
        let mut buffer = BufWriter::with_capacity(64 * 1024, writer);
        solution.write_sol(&mut buffer, interrupted)?;
        buffer.flush()?;
        let HashingWriter { hash, .. } = buffer
            .into_inner()
            .map_err(std::io::IntoInnerError::into_error)?;
        let id = ArtifactId(hash.finalize());
        file.as_file().sync_data()?;
        self.install(file, ArtifactKind::Solution, id)?;
        Ok(id)
    }

    fn install(&self, file: NamedTempFile, kind: ArtifactKind, id: ArtifactId) -> Result<()> {
        file.as_file()
            .set_permissions(Permissions::from_mode(0o400))?;
        match file.persist_noclobber(self.path(kind, id)) {
            Ok(_) => {}
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).context("commit immutable artifact"),
        }
        Ok(())
    }

    pub fn publish_best(&self, id: ArtifactId) -> Result<()> {
        fs::hard_link(
            self.path(ArtifactKind::Solution, id),
            self.solutions.join("best.sol"),
        )
        .context("publish verified best solution")
    }
}

struct HashingWriter<'file> {
    file: &'file File,
    hash: blake3::Hasher,
}

impl Write for HashingWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.file.write_all(buffer)?;
        self.hash.update(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
