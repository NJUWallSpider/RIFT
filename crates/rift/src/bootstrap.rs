use crate::{
    agent::auth::Installation,
    backend::{LocalSolver, discover, find_executable},
    config::{Backend, BackendPolicy, SolveConfig},
    package::{locked_wheels, wheel_filename},
    runtime::process::capture,
    tui::setup::{Choice, Review, SolverRow},
};
use anyhow::{Context, Result, ensure};
use rift_core::dependencies::{self, Download, LOCK};
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{self, IsTerminal},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

const DOWNLOADER: &str = include_str!("../../../scripts/install-dependency.sh");

#[cfg(test)]
mod tests {
    use super::{Backend, Downloads, LOCK, SolverStatus};

    #[test]
    fn uv_range_accepts_stable_releases_and_the_downloadable_default() {
        use super::compatible_uv;
        for version in [
            "0.11.23",
            "0.12.0",
            "0.13.12",
            "0.14.0",
            &LOCK.versions["uv_fallback"],
        ] {
            assert!(compatible_uv(version), "{version}");
        }
        for version in ["0.11.22", "0.12.0-rc.1", "0.15.0", "1.0.0", "invalid"] {
            assert!(!compatible_uv(version), "{version}");
        }
        for target in LOCK.targets.values() {
            let uv = &target.archives["uv"];
            assert!(
                uv.download
                    .url
                    .contains(&format!("/{}/", LOCK.versions["uv_fallback"]))
            );
        }
    }

    #[test]
    fn highs_uses_only_prebuilt_dependencies() {
        for target in LOCK.targets.values() {
            assert!(!target.archives.contains_key("highs-source"));
            assert!(target.archives["highs"].library.is_some());
            assert!(target.archives["highs-cli"].executable.is_some());
            assert!(target.wheels.contains_key("highspy"));
        }
    }

    #[test]
    fn missing_commercial_solvers_require_a_vendor_installation() {
        for backend in [Backend::Gurobi, Backend::Copt] {
            let mut downloads = Downloads::default();
            let error = SolverStatus::Missing
                .provision(backend, &mut downloads)
                .unwrap_err();
            assert!(error.to_string().contains("from the vendor"));
            assert!(downloads.archives.is_empty());
            assert!(
                LOCK.targets
                    .values()
                    .all(|target| !target.archives.contains_key(backend.name()))
            );
        }
    }
}

#[derive(Default)]
struct Downloads {
    setup_uv: Option<PathBuf>,
    install_elan: bool,
    lean: bool,
    archives: Vec<&'static str>,
    wheels: Vec<(&'static str, &'static Download)>,
}

impl Downloads {
    fn add(&mut self, name: &'static str) {
        if !self.archives.contains(&name) && dependencies::installed(name).is_none() {
            self.archives.push(name);
        }
    }

    fn codex(&mut self) {
        if std::env::var_os("RIFT_CODEX_PATH").is_none() && !using_fixtures() {
            self.add("codex");
        }
    }

    fn python(&mut self) -> Result<()> {
        self.add("python");
        let directory = dependencies::root()?.join("wheelhouse");
        self.wheels.extend(
            locked_wheels()?.filter(|(_, wheel)| !directory.join(wheel_filename(wheel)).is_file()),
        );
        Ok(())
    }

    fn labels(&self) -> Vec<String> {
        let mut labels: Vec<_> = self
            .archives
            .iter()
            .map(|&name| download_label(name))
            .collect();
        if !self.wheels.is_empty() {
            labels.push(format!("Adaptive Python packages ({})", self.wheels.len()));
        }
        if self.lean {
            labels.push("Lean 4.36.0 and 873 Mathlib modules via elan and Lake".into());
        }
        labels
    }

    fn python_packages(&self) -> Vec<String> {
        self.wheels
            .iter()
            .map(|(name, wheel)| {
                let version = wheel_filename(wheel)
                    .split('-')
                    .nth(1)
                    .expect("locked wheel version");
                format!("{name} {version}")
            })
            .collect()
    }
}

enum SolverStatus {
    Local(LocalSolver),
    Cached,
    Missing,
    Invalid(String),
}

impl SolverStatus {
    fn provision(&self, backend: Backend, downloads: &mut Downloads) -> Result<()> {
        match self {
            Self::Missing if backend.requires_local_installation() => anyhow::bail!(
                "Install {} from the vendor, configure its license, and set {} to the absolute library path",
                archive_label(backend.name()),
                dependencies::library_override(backend.name())
            ),
            Self::Missing => downloads.add(backend.name()),
            Self::Invalid(error) => anyhow::bail!("{error}"),
            Self::Local(_) | Self::Cached => {}
        }
        Ok(())
    }

    fn row(&self, backend: Backend) -> SolverRow {
        match self {
            Self::Local(_) => SolverRow::Ready(archive_label(backend.name()), "Local SDK"),
            Self::Cached => SolverRow::Ready(archive_label(backend.name()), "RIFT cache"),
            Self::Invalid(error) => {
                SolverRow::Invalid(archive_label(backend.name()), error.clone())
            }
            Self::Missing if backend.requires_local_installation() => {
                SolverRow::LocalRequired(archive_label(backend.name()))
            }
            Self::Missing => SolverRow::Missing(archive_label(backend.name())),
        }
    }
}

async fn survey() -> [(Backend, SolverStatus); 4] {
    async fn inspect(backend: Backend) -> (Backend, SolverStatus) {
        let solver = match discover(backend).await {
            Ok(Some(local)) => SolverStatus::Local(local),
            Ok(None) if dependencies::library(backend.name()).is_some() => SolverStatus::Cached,
            Ok(None) => SolverStatus::Missing,
            Err(error) => SolverStatus::Invalid(format!("{error:#}")),
        };
        (backend, solver)
    }

    let (highs, scip, gurobi, copt) = tokio::join!(
        inspect(Backend::Highs),
        inspect(Backend::Scip),
        inspect(Backend::Gurobi),
        inspect(Backend::Copt),
    );
    [highs, scip, gurobi, copt]
}

fn archive_label(name: &str) -> String {
    match name {
        "uv" => format!("uv {} (RIFT only)", dependencies::version("uv_fallback")),
        "elan" => format!("elan {} (RIFT only)", dependencies::version("elan")),
        "highs-cli" => format!("HiGHS {} command line", dependencies::version("highs")),
        _ => {
            let label = match name {
                "gmp" => "GMP",
                "highs" => "HiGHS",
                "scip" => "SCIP",
                "gurobi" => "Gurobi",
                "copt" => "COPT",
                "python" => "Python",
                "codex" => "Codex CLI",
                _ => name,
            };
            format!("{label} {}", dependencies::version(name))
        }
    }
}

fn download_label(name: &str) -> String {
    let label = archive_label(name);
    let companion = LOCK
        .targets
        .get(dependencies::platform())
        .and_then(|target| target.archives.get(name))
        .and_then(|archive| archive.companion.as_ref());
    if let Some(extra) = companion {
        format!("{label} + {}", extra.name)
    } else {
        label
    }
}

pub async fn setup(requested: Vec<Backend>, yes: bool) -> Result<()> {
    provision(requested, yes, false).await
}

/// Give the quick start the standard environment without suggesting optional solvers.
pub async fn quick_setup(yes: bool) -> Result<()> {
    if using_fixtures() {
        return Ok(());
    }
    provision(Vec::new(), yes, true).await
}

#[cfg(target_os = "linux")]
pub(crate) fn bubblewrap() -> PathBuf {
    std::env::var_os("RIFT_BWRAP")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/usr/bin/bwrap".into())
}

fn needs_elan() -> Result<bool> {
    Ok(std::env::var_os("RIFT_LEAN_PREFIX").is_none()
        && !private_elan()?.join("bin/lake").is_file()
        && find_executable("lake", std::iter::empty()).is_none())
}

pub fn private_elan() -> Result<PathBuf> {
    Ok(dependencies::data_dir()?.join("tools/elan"))
}

async fn provision(requested: Vec<Backend>, yes: bool, quick: bool) -> Result<()> {
    let solvers = survey().await;
    let mut downloads = Downloads {
        lean: crate::agent::Environment::check_lean().is_err(),
        ..Default::default()
    };
    let uv = match local_uv().await {
        Ok(path) => path,
        Err(error) => {
            ensure!(dependencies::installed("uv").is_none(), "{error:#}");
            downloads.add("uv");
            dependencies::root()?.join("uv/uv")
        }
    };
    if !quick || crate::package::Python::installed(uv.clone()).is_err() {
        downloads.setup_uv = Some(uv);
    }
    if downloads.lean && needs_elan()? {
        downloads.install_elan = true;
        downloads.add("elan");
    }
    downloads.add("gmp");
    downloads.python()?;
    downloads.codex();

    let mut choices = Vec::new();
    let mut optional = Vec::new();
    for (backend, status) in &solvers {
        if *backend == Backend::Highs {
            status.provision(*backend, &mut downloads)?;
            if !matches!(status, SolverStatus::Local(local) if local.executable.is_some()) {
                downloads.add("highs-cli");
            }
        } else if !quick
            && matches!(status, SolverStatus::Missing)
            && !backend.requires_local_installation()
        {
            choices.push(Choice {
                label: download_label(backend.name()),
                selected: requested.contains(backend),
            });
            optional.push(*backend);
        } else if requested.contains(backend) {
            status.provision(*backend, &mut downloads)?;
        }
    }
    let rows = solvers
        .iter()
        .map(|(backend, status)| status.row(*backend))
        .collect();
    let selected = approve(&downloads, rows, choices, yes).await?;
    for (backend, install) in optional.into_iter().zip(selected) {
        if install {
            downloads.add(backend.name());
        }
    }
    let build_lean = downloads.lean || !quick;
    if downloads.lean {
        for tool in ["git", "curl", "tar"] {
            ensure!(
                find_executable(tool, std::iter::empty()).is_some(),
                "Install {tool} and rerun rift setup"
            );
        }
        #[cfg(target_os = "linux")]
        ensure!(
            bubblewrap().is_absolute() && bubblewrap().is_file(),
            "Install bubblewrap with sudo apt install bubblewrap, then rerun rift setup"
        );
    }
    install(downloads).await?;
    if !quick {
        eprintln!("Checking the Codex CLI");
        Installation::locate().await?;
    }
    if build_lean {
        eprintln!("Preparing Lean and Mathlib. The first setup may take several minutes.");
        crate::agent::Environment::setup_lean().await?;
    }
    if !quick {
        println!(
            "RIFT is ready in {}. Run {1} start to sign in if needed and solve the example.",
            dependencies::root()?.display(),
            crate::tui::command_name()
        );
    }
    Ok(())
}

pub async fn prepare_solve(config: &mut SolveConfig, yes: bool) -> Result<crate::package::Python> {
    let python = crate::package::Python::installed(local_uv().await?)?;
    if using_fixtures() {
        return Ok(python);
    }
    if !config.settings.solver.no_verify {
        crate::agent::Environment::check_lean()?;
    }
    let backend = config.settings.solver.backend;
    let policy = &config.settings.adaptive.backends;
    let solvers = survey().await;
    let mut downloads = Downloads::default();
    downloads.add("gmp");
    downloads.codex();
    for (item, status) in &solvers {
        if *item == backend {
            status.provision(*item, &mut downloads)?;
        }
        if !policy.allows(item.name(), backend) {
            continue;
        }
        if *item == Backend::Highs {
            if !matches!(status, SolverStatus::Local(local) if local.executable.is_some()) {
                downloads.add("highs-cli");
            }
        } else if matches!(policy, BackendPolicy::Allowlist(_)) {
            status.provision(*item, &mut downloads)?;
            if !item.requires_local_installation()
                && matches!(status, SolverStatus::Local(local) if local.executable.is_none())
            {
                downloads.add(item.name());
            }
        }
    }
    approve(&downloads, Vec::new(), Vec::new(), yes).await?;
    install(downloads).await?;
    config.local_solvers = solvers
        .into_iter()
        .filter_map(|(backend, status)| match status {
            SolverStatus::Local(local) => Some((backend.name(), local)),
            _ => None,
        })
        .collect();
    Ok(python)
}

async fn approve(
    downloads: &Downloads,
    solvers: Vec<SolverRow>,
    choices: Vec<Choice>,
    yes: bool,
) -> Result<Vec<bool>> {
    let required = downloads.labels();
    let python_packages = downloads.python_packages();
    let selected: Vec<_> = choices.iter().map(|choice| choice.selected).collect();
    if required.is_empty() && choices.is_empty() {
        return Ok(selected);
    }
    if yes || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        for row in &solvers {
            eprintln!("{}", row.summary());
        }
        let pending: Vec<_> = required
            .into_iter()
            .chain(
                choices
                    .into_iter()
                    .filter(|choice| choice.selected)
                    .map(|choice| choice.label),
            )
            .collect();
        if !pending.is_empty() {
            let list = pending.join(", ");
            ensure!(
                yes,
                "downloads need approval for {list}. Re-run in a terminal or pass --yes"
            );
            eprintln!("Approved downloads · {list}");
            if !python_packages.is_empty() {
                eprintln!("Adaptive Python · {}", python_packages.join(", "));
            }
        }
        return Ok(selected);
    }
    tokio::task::spawn_blocking(move || {
        crate::tui::setup::confirm(Review {
            required,
            python_packages,
            solvers,
            choices,
        })
    })
    .await?
}

fn compatible_uv(version: &str) -> bool {
    let range = semver::VersionReq::parse(dependencies::version("uv")).expect("valid uv range");
    semver::Version::parse(version).is_ok_and(|v| range.matches(&v))
}

pub async fn uv_version(path: &Path) -> Result<String> {
    let mut command = tokio::process::Command::new(path);
    command.arg("--version");
    let (status, output, _) = capture(command, Duration::from_secs(5))
        .await
        .with_context(|| format!("read uv version at {}", path.display()))?;
    let version = output
        .strip_prefix("uv ")
        .and_then(|s| s.split_whitespace().next())
        .unwrap_or("unknown");
    ensure!(
        status.success() && compatible_uv(version),
        "uv {version} at {} is outside {}. Run rift setup to install a compatible copy",
        path.display(),
        dependencies::version("uv")
    );
    Ok(version.to_owned())
}

/// Prefer a compatible existing tool. Never replace a user's system installation.
pub async fn local_uv() -> Result<PathBuf> {
    let system = find_executable("uv", std::iter::empty());
    let fallback = dependencies::executable("uv");
    for path in system.into_iter().chain(fallback) {
        if uv_version(&path).await.is_ok() {
            return Ok(path);
        }
    }
    anyhow::bail!(
        "No compatible uv ({}). Run rift setup to install a private copy",
        dependencies::version("uv")
    )
}

pub async fn checker(yes: bool) -> Result<()> {
    if using_fixtures() {
        return Ok(());
    }
    let mut downloads = Downloads::default();
    downloads.add("gmp");
    approve(&downloads, Vec::new(), Vec::new(), yes).await?;
    install(downloads).await
}

pub async fn codex(yes: bool) -> Result<Installation> {
    let mut downloads = Downloads::default();
    downloads.codex();
    approve(&downloads, Vec::new(), Vec::new(), yes).await?;
    install(downloads).await?;
    Installation::locate().await
}

pub fn using_fixtures() -> bool {
    cfg!(feature = "test-fixtures") && std::env::var_os("RIFT_TEST_FIXTURES").is_some()
}

async fn install(downloads: Downloads) -> Result<()> {
    if downloads.archives.is_empty()
        && downloads.wheels.is_empty()
        && downloads.setup_uv.is_none()
        && !downloads.install_elan
    {
        return Ok(());
    }
    tokio::task::spawn_blocking(move || install_locked(downloads)).await?
}

fn install_locked(downloads: Downloads) -> Result<()> {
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

    for name in downloads.archives {
        let archive = target
            .archives
            .get(name)
            .with_context(|| format!("no managed download for {name}"))?;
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

    if !downloads.wheels.is_empty() {
        let directory = root.join("wheelhouse");
        fs::create_dir_all(&directory)?;
        // A first install needs many independent wheels. Limit concurrency and
        // publish each file only after its own checksum has passed.
        for batch in downloads.wheels.chunks(4) {
            std::thread::scope(|scope| -> Result<()> {
                let mut pending = Vec::new();
                for &(name, wheel) in batch {
                    let destination = directory.join(wheel_filename(wheel));
                    if destination.is_file() {
                        continue;
                    }
                    let staging = tempfile::NamedTempFile::new_in(&directory)?;
                    pending.push(scope.spawn(move || -> Result<()> {
                        fetch(name, wheel, staging.path(), true)?;
                        staging.persist(destination)?;
                        Ok(())
                    }));
                }
                for job in pending {
                    job.join()
                        .map_err(|_| anyhow::anyhow!("Python download interrupted"))??;
                }
                Ok(())
            })?;
        }
    }
    if downloads.install_elan {
        let home = private_elan()?;
        if !home.join("bin/lake").is_file() {
            let status =
                Command::new(dependencies::executable("elan").context("missing elan installer")?)
                    .args(["-y", "--no-modify-path", "--default-toolchain", "none"])
                    .env("ELAN_HOME", &home)
                    .status()
                    .context("install local Lean tool manager")?;
            ensure!(
                status.success() && home.join("bin/lake").is_file(),
                "failed to install elan"
            );
        }
    }
    if let Some(uv) = downloads.setup_uv {
        eprintln!("Preparing the shared Python environment");
        crate::package::setup(&root, &uv)?;
    }
    Ok(())
}

fn unpack(name: &str, artifact: &Download, strip: u8, directory: &Path) -> Result<()> {
    let download = directory.with_extension("tar.gz");
    fetch(name, artifact, &download, false)?;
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

fn fetch(name: &str, download: &Download, output: &Path, parallel: bool) -> Result<()> {
    eprintln!("Downloading {name}");
    let status = Command::new("/bin/bash")
        .env("RIFT_HIDE_PROGRESS", if parallel { "1" } else { "0" })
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
