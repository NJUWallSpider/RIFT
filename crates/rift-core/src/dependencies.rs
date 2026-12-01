//! Shared cache layout and version pins for RIFT and the native workers.

use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

const MANIFEST: &str = include_str!("../../../dependencies.json");

pub static LOCK: LazyLock<Lock> =
    LazyLock::new(|| serde_json::from_str(MANIFEST).expect("valid dependency lock"));

#[derive(Deserialize)]
pub struct Lock {
    pub versions: BTreeMap<String, String>,
    pub targets: BTreeMap<String, Target>,
    pub wheels: BTreeMap<String, Download>,
}

#[derive(Deserialize)]
pub struct Target {
    pub archives: BTreeMap<String, Archive>,
    pub wheels: BTreeMap<String, Download>,
}

#[derive(Deserialize)]
pub struct Download {
    pub url: String,
    pub sha256: String,
}

#[derive(Deserialize)]
pub struct Archive {
    #[serde(flatten)]
    pub download: Download,
    pub strip: u8,
    pub executable: Option<String>,
    pub library: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    pub companion: Option<Companion>,
}

#[derive(Deserialize)]
pub struct Companion {
    pub name: String,
    #[serde(flatten)]
    pub download: Download,
    pub files: BTreeMap<String, String>,
}

impl Archive {
    pub fn is_present(&self, directory: &Path) -> bool {
        directory.is_dir()
            && self
                .files
                .iter()
                .chain(&self.executable)
                .chain(&self.library)
                .chain(self.companion.iter().flat_map(|item| item.files.values()))
                .all(|file| directory.join(file).is_file())
    }
}

pub fn platform() -> &'static str {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("linux", "x86_64") if cfg!(target_env = "gnu") => "x86_64-unknown-linux-gnu",
        _ => "unsupported",
    }
}

pub fn version(name: &str) -> &'static str {
    &LOCK.versions[name]
}

pub fn data_dir() -> io::Result<PathBuf> {
    let root = env::var_os("RIFT_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            directories::ProjectDirs::from("", "", "rift").map(|dirs| dirs.data_dir().to_owned())
        })
        .ok_or_else(|| io::Error::other("could not determine RIFT's data directory"))?;
    std::path::absolute(root)
}

pub fn root() -> io::Result<PathBuf> {
    let digest = blake3::hash(MANIFEST.as_bytes()).to_hex();
    let directory = format!("{}-{}", platform(), &digest.as_str()[..16]);
    Ok(data_dir()?.join("dependencies").join(directory))
}

pub fn installed(name: &str) -> Option<PathBuf> {
    let directory = root().ok()?.join(name);
    let archive = LOCK.targets.get(platform())?.archives.get(name)?;
    archive.is_present(&directory).then_some(directory)
}

pub fn executable(name: &str) -> Option<PathBuf> {
    let relative = LOCK
        .targets
        .get(platform())?
        .archives
        .get(name)?
        .executable
        .as_ref()?;
    Some(installed(name)?.join(relative))
}

pub fn library(name: &str) -> Option<PathBuf> {
    let relative = LOCK
        .targets
        .get(platform())?
        .archives
        .get(name)?
        .library
        .as_ref()?;
    Some(installed(name)?.join(relative))
}

pub fn library_override(backend: &str) -> String {
    format!("RIFT_{}_LIBRARY", backend.to_ascii_uppercase())
}
