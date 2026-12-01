use crate::{
    backend::find_executable,
    config::{Backend, BackendPolicy},
    runtime::process::ManagedProcess,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const INSTALL: &str = include_str!("package_install.py");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    wheel: Vec<Wheel>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Wheel {
    pub name: String,
    pub file: String,
    blake3: String,
}

impl Wheel {
    pub(crate) fn version(&self) -> &str {
        self.file.split('-').nth(1).expect("catalog wheel version")
    }
}

pub fn index(directory: &Path) -> Result<String> {
    let mut wheels = Vec::new();
    let mut names = BTreeSet::new();
    for file in fs::read_dir(directory)? {
        let file = file?;
        let path = file.path();
        if path.extension().is_none_or(|extension| extension != "whl") {
            continue;
        }
        ensure!(
            file.file_type()?.is_file(),
            "{} must be a regular wheel",
            path.display()
        );
        let filename = file
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("wheel filename is not UTF-8: {}", path.display()))?;
        let name = wheel_name(&filename)?;
        ensure!(names.insert(name.clone()), "more than one wheel for {name}");
        let digest = wheel_hash(&path)?;
        wheels.push(Wheel {
            name,
            file: filename,
            blake3: digest,
        });
    }
    ensure!(!wheels.is_empty(), "catalog contains no wheels");
    wheels.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(toml::to_string_pretty(&Catalog { wheel: wheels })?)
}

pub(crate) fn freeze(
    source: &Path,
    target: &Path,
    policy: &BackendPolicy,
    baseline: Backend,
    cancel: &CancellationToken,
) -> Result<(String, Vec<Wheel>)> {
    let catalog: Catalog = toml::from_str(&fs::read_to_string(source.join("packages.lock"))?)
        .context("read frozen package catalog")?;
    fs::create_dir(target)?;
    let mut installed = Vec::new();
    let mut names = BTreeSet::new();
    for wheel in catalog.wheel {
        ensure!(
            wheel.name == wheel_name(&wheel.file)?,
            "wheel name does not match the catalog"
        );
        ensure!(
            names.insert(wheel.name.clone()),
            "duplicate wheel {}",
            wheel.name
        );
        if !permitted(&wheel.name, policy, baseline) {
            continue;
        }
        let input = source.join(&wheel.file);
        let mut input = open_wheel(&input)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(target.join(&wheel.file))?;
        let mut digest = blake3::Hasher::new();
        let mut bytes = [0; 64 * 1024];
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
        ensure!(
            digest.finalize().to_hex().as_str() == wheel.blake3,
            "hash mismatch for {}",
            wheel.file
        );
        installed.push(wheel);
    }
    let catalog = Catalog { wheel: installed };
    let text = toml::to_string_pretty(&catalog)?;
    fs::write(target.join("packages.lock"), &text)?;
    fs::set_permissions(
        target.join("packages.lock"),
        fs::Permissions::from_mode(0o400),
    )?;
    Ok((
        blake3::hash(text.as_bytes()).to_hex().to_string(),
        catalog.wheel,
    ))
}

pub async fn install(name: &str) -> Result<()> {
    ensure!(
        valid_name(name),
        "package names use lowercase ASCII letters, numbers and dashes"
    );
    let policy = std::env::var("RIFT_PACKAGE_POLICY")
        .context("package installation is scoped to an adaptive workspace")?;
    ensure!(policy != "disabled", "package installation is disabled");
    let repo = PathBuf::from(
        std::env::var_os("RIFT_PACKAGE_REPOSITORY")
            .context("this session has no frozen package catalog")?,
    );
    let links = tempfile::tempdir()?;
    let (file, pip) = verified_links(&repo, links.path(), name)?;
    let lock = tokio::task::spawn_blocking(|| -> std::io::Result<File> {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(".rift-python.lock")?;
        lock.lock()?;
        Ok(lock)
    })
    .await??;
    let command = if let Some(python) = std::env::var_os("RIFT_PYTHON") {
        let uv = find_executable("uv", std::iter::empty()).context("uv is unavailable")?;
        let mut command = Command::new(uv);
        command
            .args([
                "pip",
                "install",
                "--no-config",
                "--no-cache",
                "--offline",
                "--no-index",
                "--no-deps",
                "--python",
            ])
            .arg(python)
            .args(["--reinstall-package", name]);
        // Restore missing packages from the same closed catalog as startup.
        for wheel in fs::read_dir(links.path())? {
            command.arg(wheel?.path());
        }
        command
    } else {
        let python =
            find_executable("python3", std::iter::empty()).context("Python is unavailable")?;
        let mut command = Command::new(python);
        command
            .args(["-I", "-c", INSTALL])
            .arg(links.path())
            .arg(file)
            .arg(pip.unwrap_or_default())
            .env("PIP_CONFIG_FILE", "/dev/null");
        command
    };
    let mut process = ManagedProcess::spawn(command)?;
    ensure!(
        process.wait().await?.success(),
        "offline package installation failed"
    );
    drop(lock);
    Ok(())
}

fn verified_links(repo: &Path, links: &Path, name: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    let catalog: Catalog = toml::from_str(&fs::read_to_string(repo.join("packages.lock"))?)?;
    let mut requested = None;
    let mut pip = None;
    let mut names = BTreeSet::new();
    for wheel in catalog.wheel {
        ensure!(
            wheel.name == wheel_name(&wheel.file)?,
            "wheel name does not match the catalog"
        );
        ensure!(
            names.insert(wheel.name.clone()),
            "duplicate wheel {}",
            wheel.name
        );
        let path = repo.join(&wheel.file);
        ensure!(
            wheel_hash(&path)? == wheel.blake3,
            "frozen wheel hash mismatch for {}",
            wheel.file
        );
        let link = links.join(&wheel.file);
        symlink(path.canonicalize()?, &link)?;
        if wheel.name == name {
            requested = Some(link.clone());
        }
        if wheel.name == "pip" {
            pip = Some(link);
        }
    }
    Ok((
        requested.with_context(|| format!("package {name} is outside this session's catalog"))?,
        pip,
    ))
}

fn open_wheel(path: &Path) -> Result<File> {
    use rustix::fs::OFlags;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(rustix::fs::open(path, flags, rustix::fs::Mode::empty())?);
    ensure!(file.metadata()?.is_file(), "wheel must be a regular file");
    Ok(file)
}

fn wheel_hash(path: &Path) -> Result<String> {
    let mut digest = blake3::Hasher::new();
    digest.update_reader(open_wheel(path)?)?;
    Ok(digest.finalize().to_hex().to_string())
}

fn valid_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn wheel_name(filename: &str) -> Result<String> {
    ensure!(
        Path::new(filename)
            .file_name()
            .and_then(|name| name.to_str())
            == Some(filename)
            && filename.ends_with(".whl"),
        "invalid wheel filename"
    );
    let distribution = filename
        .split_once('-')
        .context("wheel filename has no version")?
        .0;
    let name = distribution.replace('_', "-").to_ascii_lowercase();
    ensure!(valid_name(&name), "invalid distribution name in {filename}");
    Ok(name)
}

fn permitted(name: &str, policy: &BackendPolicy, baseline: Backend) -> bool {
    let enables = |backend: &str| match policy {
        BackendPolicy::BaselineOnly => baseline.name() == backend,
        BackendPolicy::Open | BackendPolicy::All => true,
        BackendPolicy::Allowlist(list) => list.iter().any(|allowed| allowed == backend),
    };
    match name {
        // SciPy's MILP and LP interfaces include HiGHS.
        "scipy" | "highspy" => enables("highs"),
        "pyscipopt" => enables("scip"),
        "ortools" => matches!(policy, BackendPolicy::Open | BackendPolicy::All),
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
    fn generated_catalog_freezes_approved_wheels_and_rejects_changed_bytes() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("wheels");
        fs::create_dir(&source)?;
        let math = "mpmath-1.3.0-py3-none-any.whl";
        let solver = "highspy-1.15.1-cp312-cp312-manylinux_x86_64.whl";
        fs::write(source.join(math), "verified sample")?;
        fs::write(source.join(solver), "not the chosen backend")?;
        fs::write(source.join("packages.lock"), index(&source)?)?;
        let target = directory.path().join("selected");
        let cancel = CancellationToken::new();
        freeze(
            &source,
            &target,
            &BackendPolicy::BaselineOnly,
            Backend::Scip,
            &cancel,
        )?;
        assert!(target.join(math).is_file());
        assert!(!target.join(solver).exists());
        fs::write(source.join(math), "modified sample")?;
        let error = freeze(
            &source,
            &directory.path().join("changed"),
            &BackendPolicy::Open,
            Backend::Scip,
            &cancel,
        )
        .expect_err("frozen wheel must have the indexed hash");
        assert!(error.to_string().contains("hash mismatch"));
        let lock = index(&source)?.replace("name = \"highspy\"", "name = \"numpy\"");
        fs::write(source.join("packages.lock"), lock)?;
        let error = freeze(
            &source,
            &directory.path().join("aliased"),
            &BackendPolicy::BaselineOnly,
            Backend::Scip,
            &cancel,
        )
        .expect_err("a solver wheel must use its actual distribution name");
        assert!(error.to_string().contains("wheel name does not match"));
        Ok(())
    }
}
