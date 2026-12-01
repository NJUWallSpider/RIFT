use crate::config::{Backend, BackendPolicy};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub(crate) struct Wheel {
    pub name: String,
    pub file: String,
}

impl Wheel {
    pub(crate) fn version(&self) -> &str {
        self.file.split('-').nth(1).expect("wheel version")
    }
}

/// Copy the wheels this session's backend policy permits into `target`.
/// Returns a fingerprint of the copied names and bytes for the session manifest.
pub(crate) fn freeze(
    source: &Path,
    target: &Path,
    policy: &BackendPolicy,
    baseline: Backend,
    cancel: &CancellationToken,
) -> Result<(String, Vec<Wheel>)> {
    let mut wheels = Vec::new();
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(source)? {
        let file = entry?
            .file_name()
            .into_string()
            .map_err(|name| anyhow::anyhow!("wheel filename is not UTF-8: {name:?}"))?;
        if !file.ends_with(".whl") {
            continue;
        }
        let name = wheel_name(&file)?;
        ensure!(names.insert(name.clone()), "more than one wheel for {name}");
        if permitted(&name, policy, baseline) {
            wheels.push(Wheel { name, file });
        }
    }
    wheels.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    fs::create_dir(target)?;
    let mut fingerprint = blake3::Hasher::new();
    let mut bytes = [0; 64 * 1024];
    for wheel in &wheels {
        let mut input = open_wheel(&source.join(&wheel.file))?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(target.join(&wheel.file))?;
        let mut digest = blake3::Hasher::new();
        loop {
            ensure!(
                !cancel.is_cancelled(),
                "package catalog preparation interrupted"
            );
            let length = input.read(&mut bytes)?;
            if length == 0 {
                break;
            }
            digest.update(&bytes[..length]);
            output.write_all(&bytes[..length])?;
        }
        fingerprint.update(wheel.file.as_bytes());
        fingerprint.update(digest.finalize().as_bytes());
    }
    Ok((fingerprint.finalize().to_hex().to_string(), wheels))
}

fn open_wheel(path: &Path) -> Result<File> {
    use rustix::fs::OFlags;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(rustix::fs::open(path, flags, rustix::fs::Mode::empty())?);
    ensure!(file.metadata()?.is_file(), "wheel must be a regular file");
    Ok(file)
}

fn valid_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn wheel_name(filename: &str) -> Result<String> {
    let distribution = filename
        .split_once('-')
        .context("wheel filename has no version")?
        .0;
    let name = distribution.replace('_', "-").to_ascii_lowercase();
    ensure!(valid_name(&name), "invalid distribution name in {filename}");
    Ok(name)
}

fn permitted(name: &str, policy: &BackendPolicy, baseline: Backend) -> bool {
    match name {
        // SciPy's MILP and LP interfaces include HiGHS.
        "scipy" | "highspy" => policy.allows("highs", baseline),
        "pyscipopt" => policy.allows("scip", baseline),
        "ortools" => {
            matches!(policy, BackendPolicy::Open | BackendPolicy::All)
                || policy.allows("ortools", baseline)
        }
        "gurobipy" | "coptpy" => false,
        "numpy" | "networkx" | "sympy" | "mpmath" | "numba" | "llvmlite" | "pip" | "absl-py"
        | "protobuf" | "typing-extensions" | "pandas" | "python-dateutil" | "six" | "tzdata"
        | "pytz" | "immutabledict" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freeze_copies_only_wheels_the_backend_policy_permits() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("wheels");
        fs::create_dir(&source)?;
        let math = "mpmath-1.3.0-py3-none-any.whl";
        let solver = "highspy-1.15.1-cp312-cp312-manylinux_x86_64.whl";
        fs::write(source.join(math), "math sample")?;
        fs::write(source.join(solver), "not the chosen backend")?;
        fs::write(source.join("pypi.sha256"), "ignored")?;
        let target = directory.path().join("selected");
        let cancel = CancellationToken::new();
        let (_, wheels) = freeze(
            &source,
            &target,
            &BackendPolicy::BaselineOnly,
            Backend::Scip,
            &cancel,
        )?;
        assert_eq!(wheels.len(), 1);
        assert_eq!(wheels[0].version(), "1.3.0");
        assert!(target.join(math).is_file());
        assert!(!target.join(solver).exists());

        fs::write(source.join("mpmath-1.4.0-py3-none-any.whl"), "second copy")?;
        let error = freeze(
            &source,
            &directory.path().join("duplicate"),
            &BackendPolicy::Open,
            Backend::Highs,
            &cancel,
        )
        .expect_err("two wheels for one distribution must be rejected");
        assert!(error.to_string().contains("more than one wheel"));
        Ok(())
    }
}
