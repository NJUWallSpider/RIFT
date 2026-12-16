//! Deployment is driven by the same lock as the native worker and wheelhouse.
//! A source checkout is only a transport. No build script runs from it.
use super::{Engine, LOCK, SOURCES, home, offline};
use anyhow::{Context, Result, ensure};
use rift_core::dependencies;
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tokio::process::Command;

fn source() -> Result<Option<PathBuf>> {
    if let Some(path) = env::var_os("RIFT_VERIFT_SOURCE") {
        return Ok(Some(
            PathBuf::from(path)
                .canonicalize()
                .context("RIFT_VERIFT_SOURCE")?,
        ));
    }
    let exe = env::current_exe()?;
    let release = exe
        .parent()
        .context("RIFT location")?
        .join("../share/verift");
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../VERIFT");
    Ok([release, checkout]
        .into_iter()
        .find(|p| p.join("Cargo.toml").is_file()))
}

const SKILL: &str = include_str!("../../../../scripts/verift-skill.sha256");

fn skill_root(home: &Path) -> PathBuf {
    home.join(format!("guides-{}", &super::digest(SKILL.as_bytes())[..16]))
}

/// Copy only the locked VERIFT skill. Neither the host Codex configuration
/// nor an arbitrary skills directory is visible in the proof sandbox.
pub fn copy_skill(home: &Path, destination: &Path) -> Result<()> {
    checked_skill(&skill_root(home), Some(destination))
}

fn checked_skill(source: &Path, out: Option<&Path>) -> Result<()> {
    for line in SKILL.lines() {
        let (hash, name) = line.split_once("  ").context("skill pin")?;
        let raw = fs::read(source.join(name)).with_context(|| format!("read {name}"))?;
        ensure!(
            super::digest(&raw) == hash,
            "unexpected VERIFT skill file {name}"
        );
        if let Some(out) = out {
            let path = out.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, raw)?;
        }
    }
    Ok(())
}

fn install_skill(home: &Path) -> Result<()> {
    let root = skill_root(home);
    if root.is_dir() {
        return checked_skill(&root, None);
    }
    let source = source()?.context("set RIFT_VERIFT_SOURCE to install the VERIFT skill")?;
    let tmp = tempfile::tempdir_in(home)?;
    checked_skill(&source, Some(tmp.path()))?;
    fs::rename(tmp.path(), root)?;
    Ok(())
}

async fn install_author_tools(engine: &Engine) -> Result<()> {
    install_skill(&engine.home)?;
    if let Err(e) = engine.preload().await {
        eprintln!("Lean scratch checks will load imports on demand ({e:#})");
    }
    Ok(())
}

pub async fn setup(uv: &Path) -> Result<()> {
    let dir = crate::verification::private_temp()?;
    if let Ok(engine) = offline(&dir.path().join("state")) {
        install_author_tools(&engine).await?;
        println!("VERIFT        installed and pinned to RIFT dependencies");
        return Ok(());
    }
    let Some(source) = source()? else {
        eprintln!(
            "Proof unavailable. Set RIFT_VERIFT_SOURCE to the matching VERIFT checkout and run rift setup again. Only Baseline can certify a solve."
        );
        return Ok(());
    };
    let root = dir.path();
    fs::write(root.join("dependencies.json"), LOCK)?;
    fs::create_dir(root.join("scripts"))?;
    fs::write(root.join("scripts/verift-source.sha256"), SOURCES)?;
    let deps = dependencies::root()?;
    let dest = home()?;
    ensure!(
        !dest.try_exists()?,
        "invalid existing VERIFT installation at {}. Select a fresh RIFT_VERIFT_HOME",
        dest.display()
    );
    println!(
        "Building VERIFT with the RIFT wheelhouse and native HiGHS. A fresh build may download Rust and Lean toolchain components and locked packages."
    );
    let status = Command::new(deps.join("python/bin/python3"))
        .args(["-I", "-B", "-c", super::INSTALLER])
        .arg(root)
        .arg(deps)
        .arg(source)
        .arg(dest)
        .arg(uv)
        .arg(dependencies::platform())
        .kill_on_drop(true)
        .status()
        .await?;
    ensure!(status.success(), "VERIFT installation failed ({status})");
    install_author_tools(&offline(&root.join("state"))?).await
}

impl Engine {
    pub(crate) fn has_mathlib_root(&self) -> bool {
        self.home
            .join("packages/mathlib/.lake/build/lib/lean/Mathlib.olean")
            .is_file()
    }
}

fn components(engine: &Engine) -> Result<()> {
    let private = engine.home.metadata()?.permissions().mode() & 0o077 == 0;
    ensure!(private, "VERIFT installation is not private");
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(engine.home.parent().context("deployment parent")?)?;
    ensure!(
        temp.path().metadata()?.permissions().mode() & 0o077 == 0,
        "unsafe worker state"
    );
    println!(
        "VERIFT kernel  ready ({})",
        engine.doctor["kernel"]["toolchain_id"].as_str().unwrap()
    );
    println!("VERIFT native  {}", engine.settings.native);
    println!(
        "Lean VERIFT    Proof imports for base, Native and CP cases ({})",
        if engine.has_snapshot() {
            "preloaded"
        } else {
            "on demand"
        }
    );
    println!(
        "Lean Mathlib   {}",
        if engine.has_mathlib_root() {
            "Mathlib.olean installed"
        } else {
            "partial installation, use individual modules for standalone checks"
        }
    );
    for (name, enabled) in [
        ("cp-sat", engine.settings.cp_sat),
        ("highs", engine.settings.highs_numeric),
    ] {
        let probe = &engine.doctor["solvers"][name];
        println!(
            "{name:14} version={} probe={} build={} oracle={enabled}",
            probe["version"], probe["probe"], probe["build_id"]
        );
    }
    checked_skill(&skill_root(&engine.home), None)?;
    println!("VERIFT skill   {} checked files", SKILL.lines().count());
    println!("Proof storage  private installation and writable private state");
    println!("Isolation      separate tool sandboxes and sockets, host-only verification state");
    Ok(())
}

pub fn doctor() {
    let check = || -> Result<()> {
        let dir = crate::verification::private_temp()?;
        let engine = offline(&dir.path().join("state"))?;
        components(&engine)
    };
    if let Err(e) = check() {
        println!(
            "VERIFT         unavailable ({e:#}). Run rift setup. Only Baseline can certify a solve."
        );
    }
}
