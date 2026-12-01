use crate::{
    agent::auth::Installation,
    backend::find_executable,
    config::{Backend, BackendPolicy, SolveConfig},
    runtime::process::capture,
};
use anyhow::{Context, Result, ensure};
use rift_core::dependencies::{self, Download, LOCK};
use std::{
    fs::{self, DirBuilder, OpenOptions},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

const DOWNLOADER: &str = include_str!("../../../scripts/install-dependency.sh");

pub async fn setup(optional: Vec<Backend>) -> Result<()> {
    local_uv().await?;
    let archives = vec!["gmp", "highs", "highs-cli", "highs-source", "python"];
    install(archives, Some(true)).await?;
    codex().await?;
    if !optional.is_empty() {
        install(optional.into_iter().map(Backend::name).collect(), None).await?;
    }
    println!(
        "RIFT dependencies are ready in {}. Run rift login to sign in.",
        dependencies::root()?.display()
    );
    Ok(())
}

pub async fn prepare_solve(config: &SolveConfig) -> Result<PathBuf> {
    let uv = local_uv().await?;
    if using_fixtures() {
        return Ok(uv);
    }
    let backend = config.settings.solver.backend;
    let policy = &config.settings.adaptive.backends;
    let mut archives = vec!["gmp", backend.name(), "python"];
    let allow_highs = policy.allows("highs", backend);
    if allow_highs {
        archives.extend(["highs-cli", "highs-source"]);
    }
    if let BackendPolicy::Allowlist(_) = policy {
        archives.extend(
            Backend::ALL
                .into_iter()
                .filter(|item| *item != backend && *item != Backend::Highs)
                .map(Backend::name)
                .filter(|name| policy.allows(name, backend)),
        );
    }
    install(archives, Some(allow_highs)).await?;
    Ok(uv)
}

pub async fn local_uv() -> Result<PathBuf> {
    let expected = dependencies::version("uv");
    let path = find_executable("uv", std::iter::empty())
        .with_context(|| format!("install uv {expected} and add it to PATH"))?;
    let mut command = tokio::process::Command::new(&path);
    command.arg("--version");
    let (status, output, _) = capture(command, Duration::from_secs(5))
        .await
        .with_context(|| format!("read uv version at {}", path.display()))?;
    let version = output
        .strip_prefix("uv ")
        .and_then(|value| value.split_whitespace().next());
    ensure!(
        status.success() && version == Some(expected),
        "RIFT requires uv {expected} on PATH. {} reports {}",
        path.display(),
        version.unwrap_or("an unknown version")
    );
    Ok(path)
}

pub async fn checker() -> Result<()> {
    if !using_fixtures() {
        install(vec!["gmp"], None).await?;
    }
    Ok(())
}

pub async fn codex() -> Result<Installation> {
    if std::env::var_os("RIFT_CODEX_PATH").is_none() && !using_fixtures() {
        install(vec!["codex"], None).await?;
    }
    Installation::locate().await
}

pub fn using_fixtures() -> bool {
    cfg!(feature = "test-fixtures") && std::env::var_os("RIFT_TEST_FIXTURES").is_some()
}

async fn install(archives: Vec<&'static str>, wheels: Option<bool>) -> Result<()> {
    tokio::task::spawn_blocking(move || install_locked(&archives, wheels)).await?
}

fn install_locked(archives: &[&str], wheels: Option<bool>) -> Result<()> {
    let platform = dependencies::platform();
    let target = LOCK
        .targets
        .get(platform)
        .context("automatic dependencies are available on macOS arm64 and Linux x86-64")?;
    let root = dependencies::root()?;
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&root)?;
    let lock = OpenOptions::new()
        .mode(0o600)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".install.lock"))?;
    lock.lock()?;

    for &name in archives {
        let archive = &target.archives[name];
        let destination = root.join(name);
        if archive.is_present(&destination) {
            continue;
        }
        let temporary = tempfile::tempdir_in(&root)?;
        let staging = temporary.path().join("files");
        unpack(name, &archive.download, archive.strip, &staging)?;
        if let Some(companion) = &archive.companion {
            let source = temporary.path().join("companion");
            unpack(&companion.name, &companion.download, 0, &source)?;
            for (file, destination) in &companion.files {
                let destination = staging.join(destination);
                fs::create_dir_all(destination.parent().context("companion directory")?)?;
                fs::copy(source.join(file), destination)?;
            }
        }
        ensure!(archive.is_present(&staging), "incomplete {name} archive");
        if destination.exists() {
            fs::remove_dir_all(&destination)?;
        }
        fs::rename(&staging, &destination)?;
    }

    if let Some(allow_highs) = wheels {
        let directory = root.join("wheelhouse");
        fs::create_dir_all(&directory)?;
        for (name, wheel) in LOCK.wheels.iter().chain(&target.wheels) {
            if name == "highspy" && !allow_highs {
                continue;
            }
            let filename = wheel.url.rsplit('/').next().context("missing wheel name")?;
            let destination = directory.join(filename);
            if destination.is_file() {
                continue;
            }
            let staging = tempfile::NamedTempFile::new_in(&directory)?;
            fetch(name, wheel, staging.path())?;
            staging.persist(destination)?;
        }
    }
    Ok(())
}

fn unpack(name: &str, artifact: &Download, strip: u8, directory: &Path) -> Result<()> {
    let download = directory.with_extension("tar.gz");
    fetch(name, artifact, &download)?;
    fs::create_dir(directory)?;
    let status = Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .arg(format!("--strip-components={strip}"))
        .arg("-xzf")
        .arg(&download)
        .arg("-C")
        .arg(directory)
        .status()
        .context("extract dependency with tar")?;
    ensure!(status.success(), "could not extract {name}");
    Ok(())
}

fn fetch(name: &str, download: &Download, output: &Path) -> Result<()> {
    eprintln!("Downloading {name}");
    let status = Command::new("/bin/bash")
        .args([
            "-c",
            DOWNLOADER,
            "rift-install",
            &download.url,
            &download.sha256,
        ])
        .arg(output)
        .stdin(Stdio::null())
        .status()
        .with_context(|| format!("start installer for {name}"))?;
    ensure!(
        status.success(),
        "could not download and verify {name}. Run rift setup to retry"
    );
    Ok(())
}
