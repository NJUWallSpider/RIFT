use anyhow::{Context, Result, ensure};
use rift_core::{ArtifactId, dependencies};
use std::{env, fs, path::PathBuf};

#[derive(serde::Deserialize)]
pub struct Profile {
    pub prefix: PathBuf,
    pub mathlib: String,
    pub src: Option<PathBuf>,
    pub lib: Option<PathBuf>,
    #[serde(default)]
    header: bool,
    #[serde(default)]
    incremental: bool,
}

pub fn root() -> Result<PathBuf> {
    macro_rules! sources {
        ($($file:literal),+) => { concat!($(include_str!(concat!("../../../../proof/", $file)), "\0",)+) };
    }
    let hash = ArtifactId::of(
        sources!(
            "lean-toolchain",
            "lakefile.toml",
            "lake-manifest.json",
            "setup.py",
            "RiftMPS.lean",
            "RiftCP.lean",
            "NativeGate.lean",
            "RiftPrelude.lean",
            "RiftModel.lean",
            "Export.lean",
            "InspectMPS.lean"
        )
        .as_bytes(),
    );
    Ok(dependencies::root()?.join("lean").join(hash.to_string()))
}

pub fn load() -> Option<Profile> {
    let saved: Option<Profile> = root()
        .ok()
        .and_then(|p| fs::read(p.join("profile.json")).ok())
        .and_then(|b| serde_json::from_slice(&b).ok());
    if let (Some(prefix), Ok(mathlib)) = (env::var_os("RIFT_LEAN_PREFIX"), env::var("RIFT_MATHLIB"))
    {
        let prefix = PathBuf::from(prefix);
        if saved
            .as_ref()
            .is_some_and(|s| s.prefix == prefix && s.mathlib == mathlib)
        {
            return saved;
        }
        if let Some(lib) = env::var_os("RIFT_LEAN_LIB").map(PathBuf::from)
            && let Some(profile) = lib
                .parent()
                .and_then(|p| fs::read(p.join("profile.json")).ok())
                .and_then(|b| serde_json::from_slice::<Profile>(&b).ok())
            && profile.lib.as_ref() == Some(&lib)
            && profile.prefix == prefix
            && profile.mathlib == mathlib
        {
            return Some(profile);
        }
        let src = env::var_os("RIFT_MATHLIB_SRC")
            .map(PathBuf::from)
            .or_else(|| {
                env::split_paths(&mathlib).find_map(|p| {
                    let root = p.ancestors().nth(4)?;
                    root.join("Mathlib.lean").is_file().then(|| root.to_owned())
                })
            });
        return Some(Profile {
            prefix,
            mathlib,
            src,
            lib: env::var_os("RIFT_LEAN_LIB").map(PathBuf::from),
            header: false,
            incremental: false,
        });
    }
    saved
}

fn header_available(profile: &Profile) -> bool {
    profile.header
        && profile.lib.as_ref().is_some_and(|lib| {
            ["setup.json", "header", "header.deps"]
                .iter()
                .all(|file| lib.join("../imports").join(file).is_file())
        })
}

fn compiled(profile: &Profile) -> bool {
    profile.lib.as_ref().is_some_and(|lib| {
        [
            "RiftMPS.lean",
            "RiftMPS.olean",
            "RiftMPS.olean.private",
            "RiftMPS.olean.server",
            "RiftMPS.ir",
            "RiftMPS.ir.sig",
            "NativeGate.lean",
            "NativeGate.olean",
            "NativeGate.olean.private",
            "NativeGate.olean.server",
            "NativeGate.ir",
            "NativeGate.ir.sig",
            "RiftCP.olean",
            "RiftPrelude.olean",
            "RiftModel.olean",
            "../native/libRift.a",
            "../native/Export",
            "../native/InspectMPS",
        ]
        .iter()
        .all(|f| lib.join(f).is_file())
    })
}

pub fn ready() -> Result<bool> {
    let profile = root()?.join("profile.json");
    Ok(fs::read(profile)
        .ok()
        .and_then(|b| serde_json::from_slice::<Profile>(&b).ok())
        .is_some_and(|s| {
            compiled(&s)
                && (!s.header || header_available(&s))
                && ["lean", "leanc", "leanexport", "lake"]
                    .iter()
                    .all(|name| s.prefix.join("bin").join(name).is_file())
                && s.src
                    .as_ref()
                    .is_some_and(|p| p.join("Mathlib.lean").is_file())
                && env::split_paths(&s.mathlib).any(|p| p.join("Mathlib.olean").is_file())
        }))
}

pub async fn setup() -> Result<()> {
    let dir = tempfile::tempdir()?;
    super::install(dir.path())?;
    let status = tokio::process::Command::new("python3")
        .args(["-I", "-S"])
        .arg(dir.path().join("setup.py"))
        .arg(root()?)
        .status()
        .await
        .context("run Lean setup")?;
    ensure!(
        status.success(),
        "Lean setup failed. Check elan, Git and Python, or use rift setup --no-lean"
    );
    Ok(())
}

pub fn doctor() {
    let Some(s) = load() else {
        println!("Lean           missing (run rift setup)");
        return;
    };
    let full = env::split_paths(&s.mathlib).any(|p| p.join("Mathlib.olean").is_file());
    let source = s
        .src
        .as_ref()
        .is_some_and(|p| p.join("Mathlib.lean").is_file());
    println!(
        "Lean           {} (lean={}, leanc={})",
        s.prefix.display(),
        s.prefix.join("bin/lean").is_file(),
        s.prefix.join("bin/leanc").is_file()
    );
    println!("Mathlib        full={full} source={source}");
    println!(
        "Lean cache     compiled={} header={} incremental={}",
        compiled(&s),
        header_available(&s),
        s.incremental
    );
}
