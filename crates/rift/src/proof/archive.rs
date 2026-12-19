//! Length-delimited object files. The host validates every path independently.
use anyhow::{Context, Result, ensure};
use rift_core::protocol::MAX_PROOF_BYTES;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Permissions},
    io::{self, BufReader, Read, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const MAX_FILES: usize = 3072;
const MAX_NAME: usize = 1024;

fn module(path: &str) -> Result<(&str, bool)> {
    let (stem, main) = if let Some(base) = path.strip_suffix(".olean") {
        (base, true)
    } else {
        (
            path.strip_suffix(".olean.server")
                .or_else(|| path.strip_suffix(".olean.private"))
                .context("invalid olean part")?,
            false,
        )
    };
    ensure!(
        path.len() <= MAX_NAME
            && !stem.contains('.')
            && crate::report::valid_name(&stem.replace('/', ".")),
        "invalid olean path {path}"
    );
    Ok((stem, main))
}

fn collect(root: &Path, dir: &Path, files: &mut BTreeMap<String, PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let ty = entry.file_type()?;
        ensure!(
            !ty.is_symlink(),
            "symlinks are not allowed in proof directories"
        );
        let rel = path
            .strip_prefix(root)?
            .to_str()
            .context("non-UTF8 proof path")?;
        if ty.is_dir() {
            ensure!(
                rel.len() <= 512 && rel.matches('/').count() < 64,
                "proof directory nesting too deep"
            );
            collect(root, &path, files)?;
        } else if rel.ends_with(".olean")
            || rel.ends_with(".olean.server")
            || rel.ends_with(".olean.private")
        {
            ensure!(
                ty.is_file() && files.len() < MAX_FILES,
                "expected at most {MAX_FILES} regular olean files"
            );
            module(rel)?;
            ensure!(
                files.insert(rel.into(), entry.path()).is_none(),
                "duplicate_declaration: {rel}"
            );
        }
    }
    Ok(())
}

pub fn snapshot(root: &Path) -> Result<(File, u64)> {
    ensure!(
        fs::symlink_metadata(root)
            .with_context(|| format!("open proof directory {}", root.display()))?
            .is_dir(),
        "proof finish expects an olean directory"
    );
    let mut files = BTreeMap::new();
    collect(root, root, &mut files)?;
    ensure!(!files.is_empty(), "missing_module: no .olean files");
    let mut archive = tempfile::tempfile_in(std::env::current_dir()?)?;
    for (name, path) in files {
        let source = File::open(path)?;
        let size = source.metadata()?.len();
        ensure!(
            size > 0
                && size <= MAX_PROOF_BYTES
                && archive.stream_position()? + 10 + name.len() as u64 + size <= MAX_PROOF_BYTES,
            "empty object or proof archive exceeds 512 MiB"
        );
        archive.write_all(&(name.len() as u16).to_le_bytes())?;
        archive.write_all(&size.to_le_bytes())?;
        archive.write_all(name.as_bytes())?;
        ensure!(
            io::copy(&mut source.take(size), &mut archive)? == size,
            "object changed during submission"
        );
    }
    let bytes = archive.stream_position()?;
    archive.rewind()?;
    Ok((archive, bytes))
}

pub fn unpack(path: &Path, root: &Path) -> Result<Vec<String>> {
    let file = File::open(path)?;
    let mut left = file.metadata()?.len();
    ensure!(
        (1..=MAX_PROOF_BYTES).contains(&left),
        "invalid proof archive size"
    );
    let mut input = BufReader::new(file);
    let mut all = BTreeSet::new();
    let mut objects = BTreeSet::new();
    let mut parts = BTreeSet::new();
    while left != 0 {
        let mut n = [0; 2];
        let mut size = [0; 8];
        input.read_exact(&mut n)?;
        input.read_exact(&mut size)?;
        let n = u16::from_le_bytes(n) as usize;
        let size = u64::from_le_bytes(size);
        ensure!(
            n <= MAX_NAME && size > 0 && size <= MAX_PROOF_BYTES && left >= 10 + n as u64 + size,
            "invalid olean record"
        );
        left -= 10 + n as u64 + size;
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes)?;
        let name = String::from_utf8(bytes)?;
        let (stem, main) = module(&name)?;
        ensure!(
            all.len() < MAX_FILES && all.insert(name.clone()),
            "duplicate_declaration: duplicate or excessive olean files"
        );
        let key = stem.replace('/', ".");
        if main {
            objects.insert(key);
        } else {
            parts.insert(key);
        }
        let dest = root.join(&name);
        fs::create_dir_all(dest.parent().unwrap())?;
        let mut out =
            File::create_new(&dest).with_context(|| format!("duplicate_declaration: {name}"))?;
        ensure!(
            io::copy(&mut input.by_ref().take(size), &mut out)? == size,
            "truncated object"
        );
        out.set_permissions(Permissions::from_mode(0o400))?;
    }
    ensure!(
        !objects.is_empty() && parts.is_subset(&objects),
        "missing_module: orphan olean part"
    );
    Ok(objects.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_preserves_module_tree_and_private_parts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let src = root.path().join("input");
        fs::create_dir_all(src.join("My"))?;
        fs::write(src.join("Final.olean"), b"proof")?;
        fs::write(src.join("Final.lean"), b"ignored")?;
        for suffix in ["", ".server", ".private"] {
            fs::write(src.join(format!("My/Base.olean{suffix}")), b"part")?;
        }
        let (mut file, size) = snapshot(&src)?;
        fs::write(src.join("Final.olean"), b"changed")?;
        let archive = root.path().join("archive");
        assert_eq!(io::copy(&mut file, &mut File::create(&archive)?)?, size);
        let out = root.path().join("out");
        assert_eq!(unpack(&archive, &out)?, ["Final", "My.Base"]);
        assert_eq!(fs::read(out.join("Final.olean"))?, b"proof");
        assert_eq!(fs::read(out.join("My/Base.olean.private"))?, b"part");
        assert!(!out.join("Final.lean").exists());
        Ok(())
    }

    #[test]
    fn reject_incomplete_oversized_and_conflicting_snapshots() -> Result<()> {
        let root = tempfile::tempdir()?;
        let src = root.path().join("input");
        assert!(snapshot(&src).is_err());
        fs::create_dir(&src)?;
        assert!(snapshot(&src).is_err());
        File::create(src.join("Huge.olean"))?.set_len(MAX_PROOF_BYTES + 1)?;
        assert!(snapshot(&src).is_err());
        fs::remove_file(src.join("Huge.olean"))?;
        std::os::unix::fs::symlink("missing", src.join("Link.olean"))?;
        assert!(snapshot(&src).is_err());
        for files in [
            vec!["/Absolute.olean"],
            vec!["../Escape.olean"],
            vec!["Bad.Name.olean"],
            vec!["Bad.olean.private"],
            vec!["Twice.olean", "Twice.olean"],
            vec!["Source.lean"],
        ] {
            let mut archive = tempfile::NamedTempFile::new_in(root.path())?;
            for name in files {
                archive.write_all(&(name.len() as u16).to_le_bytes())?;
                archive.write_all(&1_u64.to_le_bytes())?;
                archive.write_all(name.as_bytes())?;
                archive.write_all(b"x")?;
            }
            let out = tempfile::tempdir_in(root.path())?;
            assert!(unpack(archive.path(), out.path()).is_err());
        }
        Ok(())
    }
}
