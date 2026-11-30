use crate::{
    backend::find_executable,
    config::{Backend, BackendPolicy},
    runtime::process::ManagedProcess,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tokio::process::Command;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    wheel: Vec<Wheel>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wheel {
    name: String,
    file: String,
    blake3: String,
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
        let digest = blake3::hash(&fs::read(&path)?).to_hex().to_string();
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

pub fn freeze(
    source: &Path,
    target: &Path,
    policy: &BackendPolicy,
    baseline: Backend,
) -> Result<()> {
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
        ensure!(
            fs::symlink_metadata(&input)?.is_file(),
            "wheel must be a regular file"
        );
        let contents = fs::read(&input)?;
        ensure!(
            blake3::hash(&contents).to_hex().as_str() == wheel.blake3,
            "hash mismatch for {}",
            wheel.file
        );
        let output = target.join(&wheel.file);
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(output)?
            .write_all(&contents)?;
        installed.push(wheel);
    }
    let text = toml::to_string_pretty(&Catalog { wheel: installed })?;
    fs::write(target.join("packages.lock"), text)?;
    fs::set_permissions(
        target.join("packages.lock"),
        fs::Permissions::from_mode(0o400),
    )?;
    Ok(())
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
    let catalog: Catalog = toml::from_str(&fs::read_to_string(repo.join("packages.lock"))?)?;
    let wheel = catalog
        .wheel
        .into_iter()
        .find(|entry| entry.name == name)
        .with_context(|| format!("package {name} is outside this session's catalog"))?;
    ensure!(
        wheel.name == wheel_name(&wheel.file)?,
        "wheel name does not match the catalog"
    );
    let file = repo.join(&wheel.file);
    ensure!(
        blake3::hash(&fs::read(&file)?).to_hex().as_str() == wheel.blake3,
        "frozen wheel hash mismatch"
    );
    let python = find_executable("python3", std::iter::empty()).context("Python is unavailable")?;
    let mut command = Command::new(python);
    command
        .args([
            "-m",
            "pip",
            "install",
            "--disable-pip-version-check",
            "--no-index",
            "--find-links",
        ])
        .arg(&repo)
        .args(["--target", ".rift-python"])
        .arg(file);
    let mut process = ManagedProcess::spawn(command)?;
    ensure!(
        process.wait().await?.success(),
        "offline package installation failed"
    );
    Ok(())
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
        | "immutabledict" => true,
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
        freeze(
            &source,
            &target,
            &BackendPolicy::BaselineOnly,
            Backend::Scip,
        )?;
        assert!(target.join(math).is_file());
        assert!(!target.join(solver).exists());
        fs::write(source.join(math), "modified sample")?;
        let error = freeze(
            &source,
            &directory.path().join("changed"),
            &BackendPolicy::Open,
            Backend::Scip,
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
        )
        .expect_err("a solver wheel must use its actual distribution name");
        assert!(error.to_string().contains("wheel name does not match"));
        Ok(())
    }
}
