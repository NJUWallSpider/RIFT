use anyhow::{Context, Result, ensure};
use rift_core::ArtifactId;
use std::{
    collections::BTreeSet,
    fs::{self, File, Permissions},
    io::{Read, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const MAX: u64 = 512 << 20;
fn entries(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    ensure!(
        dir.symlink_metadata()?.is_dir() && dir.strip_prefix(root)?.components().count() < 32,
        "invalid submission directory"
    );
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            entries(root, &path, out)?
        } else {
            ensure!(
                kind.is_file() && out.len() < 2048,
                "unexpected file or excessive file count"
            );
            out.push(path);
        }
    }
    Ok(())
}
pub fn tree_hash(root: &Path) -> Result<String> {
    let mut paths = Vec::new();
    entries(root, root, &mut paths)?;
    ensure!(!paths.is_empty(), "empty bundle");
    paths.sort();
    let mut hash = blake3::Hasher::new();
    for path in paths {
        let mut file = File::open(&path)?;
        let name = path.strip_prefix(root)?.as_os_str().as_encoded_bytes();
        hash.update(&(name.len() as u64).to_be_bytes())
            .update(name)
            .update(&file.metadata()?.len().to_be_bytes());
        hash.update_reader(&mut file)?;
    }
    Ok(hash.finalize().to_string())
}
fn allowed(name: &str) -> bool {
    if name.len() > 512
        || !name.split('/').all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.chars().all(|c| c.is_alphanumeric() || "_-.'".contains(c))
        })
    {
        return false;
    }
    matches!(
        name,
        "case/case.json"
            | "case/binding.json"
            | "case/schema.json"
            | "case/parameters.json"
            | "case/obligations.json"
            | "case/source.mps"
            | "case/source.mps.gz"
            | "case/source.json"
            | "proof/Solution.lean"
    ) || (name.starts_with("proof/Proof/") && name.ends_with(".lean"))
}
/// Only the client opens author paths. The server reconstructs an allowlisted
/// tree from a bounded stream of (name length, byte length, name, bytes).
pub fn pack(case: &Path, proof: &Path) -> Result<(File, u64, ArtifactId)> {
    pack_inputs(case, Some(proof))
}

pub fn pack_inputs(case: &Path, proof: Option<&Path>) -> Result<(File, u64, ArtifactId)> {
    let mut out = tempfile::tempfile()?;
    for (base, root) in std::iter::once(("case", case)).chain(proof.map(|p| ("proof", p))) {
        let mut paths = Vec::new();
        entries(root, root, &mut paths)?;
        paths.sort();
        for path in paths {
            let name = format!(
                "{base}/{}",
                path.strip_prefix(root)?
                    .to_str()
                    .context("non UTF-8 path")?
            );
            ensure!(allowed(&name), "unsupported submission file {name}");
            let mut input = File::open(path)?;
            let size = input.metadata()?.len();
            ensure!(
                size <= MAX && out.stream_position()? + size + name.len() as u64 + 10 <= MAX,
                "submission too large"
            );
            out.write_all(&(name.len() as u16).to_be_bytes())?;
            out.write_all(&size.to_be_bytes())?;
            out.write_all(name.as_bytes())?;
            ensure!(
                std::io::copy(&mut input, &mut out)? == size,
                "file changed during submission"
            );
        }
    }
    let size = out.stream_position()?;
    out.rewind()?;
    let digest = ArtifactId(blake3::Hasher::new().update_reader(&mut out)?.finalize());
    out.rewind()?;
    Ok((out, size, digest))
}

pub fn unpack(input: File, root: &Path, id: ArtifactId) -> Result<()> {
    unpack_inputs(input, root, id, true).map(|_| ())
}
pub fn unpack_inputs(
    mut input: File,
    root: &Path,
    id: ArtifactId,
    proof: bool,
) -> Result<ArtifactId> {
    let size = input.metadata()?.len();
    ensure!(size <= MAX && size > 0, "invalid snapshot size");
    input.rewind()?;
    ensure!(
        blake3::Hasher::new().update_reader(&mut input)?.finalize() == id.0,
        "snapshot digest mismatch"
    );
    input.rewind()?;
    fs::create_dir(root)?;
    // A prepared job is the case-only prefix of every proof submission.
    // Derive its ID here from the authenticated stream, not a client hint.
    let mut case_end = None;
    let mut files = BTreeSet::new();
    while input.stream_position()? < size {
        let mut header = [0; 10];
        input.read_exact(&mut header)?;
        let n = u16::from_be_bytes(header[..2].try_into()?) as usize;
        let len = u64::from_be_bytes(header[2..].try_into()?);
        ensure!(
            n <= 512 && len <= MAX && files.len() < 2048,
            "invalid entry"
        );
        let mut name = vec![0; n];
        input.read_exact(&mut name)?;
        let name = String::from_utf8(name)?;
        ensure!(
            allowed(&name) && (proof || name.starts_with("case/")) && files.insert(name.clone()),
            "invalid or duplicate entry"
        );
        if name.starts_with("proof/") {
            if case_end.is_none() {
                case_end = Some(input.stream_position()? - 10 - n as u64);
            }
        } else {
            ensure!(case_end.is_none(), "case entries must precede the proof");
        }
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut file = File::create_new(&path)?;
        ensure!(
            std::io::copy(&mut (&mut input).take(len), &mut file)? == len,
            "truncated snapshot"
        );
        file.set_permissions(Permissions::from_mode(0o400))?;
        file.sync_all()?;
    }
    ensure!(
        files.contains("case/case.json") && (!proof || files.contains("proof/Solution.lean")),
        "missing case or proof"
    );
    if let Some(end) = case_end {
        input.rewind()?;
        return Ok(ArtifactId(
            blake3::Hasher::new()
                .update_reader(input.take(end))?
                .finalize(),
        ));
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn submitted_case_matches_its_warmup_independently_of_proof() -> Result<()> {
        let root = tempfile::tempdir()?;
        let case = root.path().join("case");
        let proof = root.path().join("proof");
        fs::create_dir(&case)?;
        fs::create_dir(&proof)?;
        fs::write(case.join("case.json"), b"{}")?;
        let (_, _, warm) = pack_inputs(&case, None)?;
        for version in ["a", "b"] {
            fs::write(proof.join("Solution.lean"), version)?;
            let (file, _, full) = pack(&case, &proof)?;
            assert_ne!(warm, full);
            assert_eq!(
                unpack_inputs(file, &root.path().join(version), full, true)?,
                warm
            );
        }
        Ok(())
    }
}
