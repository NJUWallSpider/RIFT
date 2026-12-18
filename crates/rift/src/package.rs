use anyhow::{Context, Result, ensure};
use rift_core::dependencies::{self, Download, LOCK};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub(crate) struct Wheel {
    pub name: String,
    pub file: String,
}

impl Wheel {
    pub(crate) fn version(&self) -> &str {
        self.file.split('-').nth(1).expect("wheel version")
    }
}

pub(crate) fn locked_wheels(
    allow_highs: bool,
) -> Result<impl Iterator<Item = (&'static str, &'static Download)>> {
    let target = LOCK
        .targets
        .get(dependencies::platform())
        .context("automatic dependencies are available on macOS arm64 and Linux x86-64")?;
    Ok(LOCK
        .wheels
        .iter()
        .chain(&target.wheels)
        .filter(move |(name, _)| name.as_str() != "highspy" || allow_highs)
        .map(|(name, wheel)| (name.as_str(), wheel)))
}

pub(crate) fn wheel_filename(wheel: &Download) -> &str {
    wheel.url.rsplit('/').next().expect("locked wheel filename")
}

/// Verify and stage the selected immutable inputs before creating the session environment.
pub(crate) fn freeze(
    source: &Path,
    target: &Path,
    selected: impl Iterator<Item = (&'static str, &'static Download)>,
    cancel: &CancellationToken,
) -> Result<(String, Vec<Wheel>)> {
    let mut selected: Vec<_> = selected.collect();
    selected.sort_unstable_by_key(|(name, _)| *name);
    let mut wheels = Vec::with_capacity(selected.len());
    fs::create_dir(target)?;
    let mut fingerprint = blake3::Hasher::new();
    let mut bytes = [0; 64 * 1024];
    for (name, package) in selected {
        let file = wheel_filename(package);
        let mut input = open_wheel(&source.join(file)).with_context(|| format!("read {file}"))?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(target.join(file))?;
        let mut digest = Sha256::new();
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
        let digest = digest.finalize();
        ensure!(
            format!("{digest:x}") == package.sha256,
            "cached wheel {file} does not match the locked SHA-256"
        );
        fingerprint.update(file.as_bytes());
        fingerprint.update(&digest);
        wheels.push(Wheel {
            name: name.to_owned(),
            file: file.to_owned(),
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[derive(serde::Deserialize)]
    struct PythonLock {
        package: Vec<LockedPackage>,
    }

    #[derive(serde::Deserialize)]
    struct LockedPackage {
        name: String,
        version: String,
        #[serde(default)]
        wheels: Vec<LockedWheel>,
    }

    #[derive(serde::Deserialize)]
    struct LockedWheel {
        url: String,
        hash: String,
    }

    #[test]
    fn release_wheels_match_uv_lock_on_both_platforms() -> Result<()> {
        let project: toml::Table = toml::from_str(include_str!("../../../pyproject.toml"))?;
        assert_eq!(
            project["project"]["requires-python"].as_str().unwrap(),
            format!("=={}", dependencies::version("python"))
        );
        assert_eq!(
            project["tool"]["uv"]["required-version"].as_str().unwrap(),
            format!("=={}", dependencies::version("uv"))
        );
        assert_eq!(
            include_str!("../../../.python-version").trim(),
            dependencies::version("python")
        );

        let lock: PythonLock = toml::from_str(include_str!("../../../uv.lock"))?;
        let lock: BTreeMap<_, _> = lock
            .package
            .iter()
            .filter(|pkg| pkg.name != "rift-adaptive")
            .map(|pkg| (pkg.name.as_str(), pkg))
            .collect();
        for target in LOCK.targets.values() {
            let mut names = BTreeSet::new();
            for (name, wheel) in LOCK.wheels.iter().chain(&target.wheels) {
                assert!(names.insert(name.as_str()), "duplicate wheel for {name}");
                let package = lock[name.as_str()];
                assert_eq!(
                    wheel_filename(wheel).split('-').nth(1),
                    Some(package.version.as_str())
                );
                assert!(
                    package.wheels.iter().any(|locked| {
                        locked.url == wheel.url
                            && locked.hash.strip_prefix("sha256:") == Some(&wheel.sha256)
                    }),
                    "unlocked artifact for {name}"
                );
            }
            assert_eq!(names, lock.keys().copied().collect());
        }
        assert!(locked_wheels(true)?.any(|(name, _)| name == "highspy"));
        assert!(!locked_wheels(false)?.any(|(name, _)| name == "highspy"));
        Ok(())
    }

    #[test]
    fn freeze_ignores_stale_wheels_and_checks_selected_bytes() -> Result<()> {
        static MATH: std::sync::LazyLock<Download> = std::sync::LazyLock::new(|| Download {
            url: "https://example.com/mpmath-1.3.0-py3-none-any.whl".into(),
            sha256: format!("{:x}", Sha256::digest(b"math sample")),
        });
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("wheels");
        fs::create_dir(&source)?;
        let math = wheel_filename(&MATH);
        fs::write(source.join(math), "math sample")?;
        let stale = "mpmath-1.2.0-py3-none-any.whl";
        fs::write(source.join(stale), "old wheel")?;
        let target = directory.path().join("selected");
        let cancel = CancellationToken::new();
        let selected = std::iter::once(("mpmath", &*MATH));
        let (_, wheels) = freeze(&source, &target, selected.clone(), &cancel)?;
        assert_eq!(wheels.len(), 1);
        assert_eq!(wheels[0].version(), "1.3.0");
        assert!(target.join(math).is_file());
        assert!(!target.join(stale).exists());

        fs::write(source.join(math), "changed bytes")?;
        let error = freeze(
            &source,
            &directory.path().join("changed"),
            selected,
            &cancel,
        )
        .expect_err("the selected wheel must match the locked bytes");
        assert!(error.to_string().contains("locked SHA-256"));
        Ok(())
    }
}
