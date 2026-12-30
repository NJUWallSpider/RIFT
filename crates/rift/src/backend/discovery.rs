use super::{executable_candidates, probe_library, worker_path};
use crate::{config::Backend, runtime::process::capture};
use anyhow::{Context, Result, ensure};
use rift_core::dependencies::{self, LOCK};
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone)]
pub(crate) struct LocalSolver {
    pub library: PathBuf,
    pub executable: Option<PathBuf>,
}

const fn command(backend: Backend) -> &'static str {
    match backend {
        Backend::Highs => "highs",
        Backend::Scip => "scip",
        Backend::Gurobi => "gurobi_cl",
        Backend::Copt => "copt_cmd",
    }
}

pub(crate) async fn discover(backend: Backend) -> Result<Option<LocalSolver>> {
    let managed = dependencies::library(backend.name()).and_then(|path| path.canonicalize().ok());
    let variable = dependencies::library_override(backend.name());
    if let Some(path) = env::var_os(&variable) {
        let path = PathBuf::from(path);
        ensure!(
            path.is_absolute(),
            "{variable} must be an absolute library path"
        );
        let library = path
            .canonicalize()
            .with_context(|| format!("resolve {variable} at {}", path.display()))?;
        let worker = worker_path(backend)?;
        probe_library(backend, &worker, Some(&library), true)
            .await
            .with_context(|| format!("check {variable} at {}", library.display()))?;
        // An explicit path to RIFT's own library is still a managed install.
        // In particular HiGHS uses the separate, self-contained highs-cli
        // archive inside the sandbox, even when the native SDK has a bin/.
        if managed.as_ref() == Some(&library) {
            return Ok(None);
        }
        return Ok(Some(installation(backend, library, &path).await));
    }

    let candidates = candidates(backend);
    if candidates.is_empty() {
        return Ok(None);
    }
    let worker = worker_path(backend)?;
    let mut checked = HashSet::new();
    for path in candidates {
        let Ok(library) = path.canonicalize() else {
            continue;
        };
        if managed.as_ref() == Some(&library) || !checked.insert(library.clone()) {
            continue;
        }
        if probe_library(backend, &worker, Some(&library), true)
            .await
            .is_ok()
        {
            return Ok(Some(installation(backend, library, &path).await));
        }
    }
    Ok(None)
}

async fn installation(backend: Backend, library: PathBuf, found: &Path) -> LocalSolver {
    let bins: Vec<_> = [library.as_path(), found]
        .into_iter()
        .filter_map(|path| {
            let lib_dir = path.parent()?;
            let mut prefix = lib_dir.parent()?;
            if lib_dir.file_name()?.to_str()?.ends_with("-linux-gnu") {
                prefix = prefix.parent()?;
            }
            Some(prefix.join("bin"))
        })
        .collect();
    let mut executable = None;
    for (path, actual) in executable_candidates(command(backend), bins.iter().cloned()) {
        if path
            .parent()
            .is_some_and(|parent| bins.iter().any(|bin| bin == parent))
            && usable_command(backend, &actual, &library).await
        {
            executable = Some(actual);
            break;
        }
    }
    LocalSolver {
        library,
        executable,
    }
}

async fn usable_command(backend: Backend, path: &Path, library: &Path) -> bool {
    // copt_cmd has no version option. Its paired SDK library has already
    // been checked and the executable comes from that installation's bin/.
    if backend == Backend::Copt {
        return true;
    }
    let mut command = tokio::process::Command::new(path);
    command.arg("--version");
    if cfg!(target_os = "macos")
        && backend == Backend::Gurobi
        && let Some(directory) = library.parent()
    {
        command.env("DYLD_LIBRARY_PATH", directory);
    }
    let expected = dependencies::version(backend.name());
    capture(command, Duration::from_secs(3))
        .await
        .is_ok_and(|(status, stdout, stderr)| {
            status.success()
                && [&stdout, &stderr].into_iter().any(|text| {
                    text.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '.')
                        .any(|word| word.trim_start_matches('v') == expected)
                })
        })
}

fn candidates(backend: Backend) -> Vec<PathBuf> {
    let Some(target) = LOCK.targets.get(dependencies::platform()) else {
        return Vec::new();
    };
    let name = backend.name();
    let library = Path::new(match backend {
        Backend::Gurobi if cfg!(target_os = "macos") => "libgurobi140.dylib",
        Backend::Gurobi => "libgurobi140.so",
        Backend::Copt if cfg!(target_os = "macos") => "libcopt.dylib",
        Backend::Copt => "libcopt.so",
        Backend::Highs | Backend::Scip => target.archives[name]
            .library
            .as_deref()
            .expect("native library"),
    });
    let filename = library.file_name().unwrap().to_str().unwrap();
    let stem = library.file_stem().unwrap().to_str().unwrap();
    let version = dependencies::version(name);
    let vendor_vars: &[&str] = match backend {
        Backend::Highs => &["HIGHS_HOME"],
        Backend::Scip => &["SCIPOPTDIR", "SCIP_HOME"],
        Backend::Gurobi => &["GUROBI_HOME"],
        Backend::Copt => &["COPT_HOME"],
    };

    let mut prefixes: Vec<_> = vendor_vars
        .iter()
        .copied()
        .chain(["CONDA_PREFIX"])
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .collect();
    let gurobi = format!("gurobi{}", version.replace('.', ""));
    match backend {
        Backend::Gurobi if cfg!(target_os = "macos") => {
            prefixes.push(Path::new("/Library").join(&gurobi).join("macos_universal2"));
        }
        Backend::Gurobi => prefixes.push(Path::new("/opt").join(&gurobi).join("linux64")),
        Backend::Scip => prefixes.extend([
            PathBuf::from("/opt/scip"),
            PathBuf::from(format!("/opt/scipoptsuite-{version}")),
        ]),
        Backend::Copt => {
            prefixes.extend(["/Applications/copt80", "/opt/copt80"].map(PathBuf::from))
        }
        Backend::Highs => {}
    }
    for (found, actual) in executable_candidates(command(backend), std::iter::empty()) {
        prefixes.extend(
            [found, actual]
                .iter()
                .filter_map(|file| file.parent()?.parent().map(Path::to_path_buf)),
        );
    }
    prefixes.extend([
        Path::new("/opt/homebrew/opt").join(name),
        Path::new("/usr/local/opt").join(name),
        PathBuf::from("/opt/homebrew"),
        PathBuf::from("/usr/local"),
        PathBuf::from("/usr"),
    ]);
    prefixes.extend(env::var_os("HOME").map(|home| PathBuf::from(home).join(".local")));
    let mut directories: Vec<_> = prefixes
        .into_iter()
        .filter(|prefix| prefix.is_absolute())
        .flat_map(|prefix| {
            [
                prefix.join("lib"),
                prefix.join("lib64"),
                prefix.join("lib/x86_64-linux-gnu"),
            ]
        })
        .collect();
    for key in ["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH"] {
        if let Some(value) = env::var_os(key) {
            directories
                .extend(env::split_paths(&value).filter(|directory| directory.is_absolute()));
        }
    }

    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    let linux_prefix = format!("{filename}.");
    let mac_prefix = format!("{stem}.");
    for directory in directories
        .into_iter()
        .filter(|dir| seen.insert(dir.clone()))
    {
        let plain = directory.join(filename);
        if plain.is_file() {
            candidates.push(plain);
        }
        if let Ok(entries) = fs::read_dir(directory) {
            let mut versioned: Vec<_> = entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    name.starts_with(&linux_prefix)
                        || (name.starts_with(&mac_prefix)
                            && name.ends_with(".dylib")
                            && name != filename)
                })
                .map(|entry| entry.path())
                .collect();
            versioned.sort_unstable();
            candidates.extend(versioned);
        }
    }
    candidates
}
