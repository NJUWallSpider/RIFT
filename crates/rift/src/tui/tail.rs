//! Bounded incremental reads. The files on disk are the complete record.

use anyhow::Result;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const MAX_READ: u64 = 128 * 1024;

#[derive(Default)]
pub(super) struct Tail {
    path: PathBuf,
    identity: Option<(u64, u64)>,
    position: u64,
    pending: Vec<u8>,
    skipping: bool,
    clipped: bool,
}

impl Tail {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            ..Default::default()
        }
    }

    pub fn clipped_path(&self) -> Option<&Path> {
        self.clipped.then_some(&self.path)
    }

    /// Pass only complete lines, even across UTF-8 splits and very long writes.
    pub fn poll(&mut self, mut line: impl FnMut(&[u8])) -> Result<bool> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let meta = file.metadata()?;
        let identity = (meta.dev(), meta.ino());
        let length = meta.len();
        if self.identity.replace(identity) != Some(identity) || length < self.position {
            self.position = 0;
            self.pending.clear();
            self.skipping = false;
        }
        if length == self.position {
            return Ok(false);
        }
        if length - self.position > MAX_READ {
            self.position = length - MAX_READ;
            self.pending.clear();
            self.skipping = true;
            self.clipped = true;
        }
        file.seek(SeekFrom::Start(self.position))?;
        let mut data = Vec::new();
        file.take(MAX_READ).read_to_end(&mut data)?;
        self.position += data.len() as u64;
        for piece in data.split_inclusive(|&byte| byte == b'\n') {
            if self.pending.len() + piece.len() > MAX_READ as usize {
                self.pending.clear();
                self.skipping = true;
                self.clipped = true;
            }
            if !self.skipping {
                self.pending.extend_from_slice(piece);
            }
            if piece.ends_with(b"\n") {
                if self.pending.len() > 1 {
                    line(&self.pending[..self.pending.len() - 1]);
                }
                self.pending.clear();
                self.skipping = false;
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tail_tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn partial_utf8_waits_for_a_complete_record_and_truncation_resets_state() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("events");
        let mut reader = Tail::new(path.clone());
        let mut records = vec![];
        assert!(!reader.poll(|_| unreachable!())?);
        let bytes = "一条记录\nincomplete".as_bytes();
        fs::write(&path, &bytes[..2])?;
        assert!(reader.poll(|_| unreachable!())?);
        fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(&bytes[2..])?;
        assert!(reader.poll(|line| records.push(line.to_vec()))?);
        assert!(!reader.poll(|_| unreachable!())?);
        fs::write(path, "next\n")?;
        assert!(reader.poll(|line| records.push(line.to_vec()))?);
        assert_eq!(records, ["一条记录".as_bytes(), b"next"]);
        Ok(())
    }

    #[test]
    fn clipped_backlog_and_split_oversize_records_never_publish_a_suffix() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("events");
        let mut reader = Tail::new(path.clone());
        let bytes = vec![b'x'; MAX_READ as usize + 5];
        fs::write(&path, &bytes)?;
        reader.poll(|_| unreachable!())?;
        assert_eq!(reader.clipped_path(), Some(path.as_path()));
        let mut log = fs::OpenOptions::new().append(true).open(&path)?;
        log.write_all(b"bogus\nfirst\n")?;
        let mut seen = vec![];
        reader.poll(|line| seen.push(line.to_vec()))?;
        for _ in 0..3 {
            log.write_all(&bytes[..MAX_READ as usize / 2])?;
            reader.poll(|_| unreachable!())?;
            assert!(reader.pending.len() <= MAX_READ as usize);
        }
        log.write_all(b"bogus\nsecond\n")?;
        reader.poll(|line| seen.push(line.to_vec()))?;
        assert_eq!(seen, [b"first".as_slice(), b"second"]);
        Ok(())
    }

    #[test]
    fn same_size_replacement_is_read_from_the_start() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("events");
        let mut reader = Tail::new(path.clone());
        fs::write(&path, "old")?;
        reader.poll(|_| unreachable!())?;
        fs::rename(&path, dir.path().join("old"))?;
        fs::write(path, "hi\n")?;
        let mut seen = vec![];
        reader.poll(|line| seen.push(line.to_vec()))?;
        assert_eq!(seen, [b"hi"]);
        assert!(reader.clipped_path().is_none());
        Ok(())
    }
}
