//! All sessions share the read-only Python environment published by setup.
use super::{Wheel, freeze, locked_wheels, wheel_filename};
use anyhow::{Context, Result, ensure};
use rift_core::dependencies;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MARKER: &str = ".rift-ready";

#[derive(Clone)]
pub(crate) struct Catalog {
    pub hash: String,
    pub wheels: Vec<Wheel>,
}

impl Catalog {
    fn locked() -> Result<Self> {
        let mut selected: Vec<_> = locked_wheels()?.collect();
        selected.sort_unstable_by_key(|(name, _)| *name);
        let mut hash = blake3::Hasher::new();
        let mut wheels = Vec::new();
        for (name, download) in selected {
            let file = wheel_filename(download);
            // Preserve the original wheelhouse fingerprint (filename + raw SHA-256).
            hash.update(file.as_bytes());
            for pair in download.sha256.as_bytes().chunks_exact(2) {
                hash.update(&[u8::from_str_radix(std::str::from_utf8(pair)?, 16)?]);
            }
            wheels.push(Wheel {
                name: name.into(),
                file: file.into(),
            });
        }
        Ok(Self {
            hash: hash.finalize().to_string(),
            wheels,
        })
    }
}

pub(crate) struct Python {
    pub uv: PathBuf,
    pub executable: PathBuf,
    pub base: PathBuf,
    pub catalog: Option<Catalog>,
}

impl Python {
    pub fn prefix(&self) -> Result<&Path> {
        self.executable
            .parent()
            .and_then(Path::parent)
            .context("Python installation has no prefix")
    }

    pub fn installed(uv: PathBuf) -> Result<Self> {
        #[cfg(feature = "test-fixtures")]
        if crate::bootstrap::using_fixtures() {
            let base = PathBuf::from("/usr/bin/python3");
            let executable = std::env::var_os("RIFT_TEST_SOLVER_PYTHON")
                .map(PathBuf::from)
                .unwrap_or_else(|| base.clone());
            return Ok(Self {
                uv,
                executable,
                base,
                catalog: None,
            });
        }
        Self::load(&dependencies::root()?, uv)
    }

    fn load(root: &Path, uv: PathBuf) -> Result<Self> {
        // Resolve the published generation once. A later setup must never
        // switch a running Agent or its trusted solver service to a new tree.
        let load = || -> Result<Self> {
            let root = root.canonicalize()?;
            let prefix = root.join("venv").canonicalize()?;
            ensure!(
                prefix.parent() == Some(root.as_path())
                    && prefix
                        .file_name()
                        .is_some_and(|n| n.as_encoded_bytes().starts_with(b".venv-")),
                "invalid Python environment location"
            );
            let base = root.join("python/bin/python3").canonicalize()?;
            let catalog = Catalog::locked()?;
            check_ready(&prefix, &base, &catalog)?;
            Ok(Self {
                uv,
                executable: prefix.join("bin/python"),
                base,
                catalog: Some(catalog),
            })
        };
        load().context("Shared Python environment is missing or outdated. Run rift setup")
    }
}

fn site(prefix: &Path) -> PathBuf {
    let (minor, _) = dependencies::version("python")
        .rsplit_once('.')
        .expect("pinned CPython");
    prefix.join(format!("lib/python{minor}/site-packages"))
}

// No Python subprocess or wheel I/O during a solve. Check the installed
// distributions against the lock and the metadata sealed during setup.
fn fingerprint(prefix: &Path, base: &Path, catalog: &Catalog) -> Result<String> {
    let exe = prefix.join("bin/python");
    ensure!(
        exe.canonicalize()? == base && base.metadata()?.permissions().mode() & 0o111 != 0,
        "wrong Python interpreter"
    );
    let packages = site(prefix);
    ensure!(packages.join("highspy").is_dir(), "missing highspy package");
    let mut hash = blake3::Hasher::new();
    for value in [
        "v1",
        dependencies::version("python"),
        dependencies::version("uv"),
        &catalog.hash,
    ] {
        hash.update(value.as_bytes());
        hash.update(&[0]);
    }
    hash.update(prefix.as_os_str().as_encoded_bytes());
    hash.update(base.as_os_str().as_encoded_bytes());
    hash.update(&fs::read(prefix.join("pyvenv.cfg"))?);
    let mut entries = fs::read_dir(&packages)?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    for name in entries {
        hash.update(name.as_encoded_bytes());
        hash.update(&[0]);
    }
    for wheel in &catalog.wheels {
        let name = wheel.file.split('-').next().expect("locked wheel");
        let meta = packages.join(format!("{name}-{}.dist-info/METADATA", wheel.version()));
        hash.update(&fs::read(&meta).with_context(|| format!("read {}", meta.display()))?);
    }
    Ok(hash.finalize().to_string())
}

fn check_ready(prefix: &Path, base: &Path, catalog: &Catalog) -> Result<()> {
    for path in [
        prefix.to_owned(),
        prefix.join("bin"),
        prefix.join("pyvenv.cfg"),
        site(prefix),
        prefix.join(MARKER),
    ] {
        let m = path.symlink_metadata()?;
        ensure!(
            !m.is_symlink() && m.permissions().mode() & 0o222 == 0,
            "unsealed Python path {}",
            path.display()
        );
    }
    ensure!(
        fs::read_to_string(prefix.join(MARKER))? == fingerprint(prefix, base, catalog)?,
        "Python environment integrity check failed"
    );
    Ok(())
}

fn seal(path: &Path) -> Result<()> {
    let metadata = path.symlink_metadata()?;
    if metadata.is_symlink() {
        return Ok(());
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            seal(&entry?.path())?;
        }
    }
    fs::set_permissions(
        path,
        fs::Permissions::from_mode(metadata.permissions().mode() & 0o555),
    )?;
    Ok(())
}

fn run(command: &mut Command, work: &Path, label: &str) -> Result<()> {
    let result = command
        .env_clear()
        .current_dir(work)
        .stdin(Stdio::null())
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", work)
        .env("TMPDIR", work)
        .env("UV_CACHE_DIR", work.join("cache"))
        .env("UV_NO_CONFIG", "1")
        .env("UV_NO_ENV_FILE", "1")
        .env("UV_PYTHON_DOWNLOADS", "never")
        .env("UV_OFFLINE", "1")
        .env("UV_LINK_MODE", "copy")
        .env("OPENBLAS_NUM_THREADS", "1")
        .env("OMP_NUM_THREADS", "1")
        .output()
        .with_context(|| format!("start {label}"))?;
    ensure!(
        result.status.success(),
        "{label} failed ({}): {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}

fn check_imports(uv: &Path, prefix: &Path, work: &Path) -> Result<()> {
    let python = prefix.join("bin/python");
    run(
        Command::new(uv)
            .args(["pip", "check", "--quiet", "--python"])
            .arg(&python),
        work,
        "uv pip check",
    )?;
    run(
        Command::new(python)
            .args([
                "-I",
                "-B",
                "-c",
                r#"
import highspy, sys
import numpy, scipy.optimize, numba, pandas, sympy, bitarray, gmpy2, z3
from ortools.sat.python import cp_model
from pysat.solvers import Solver
assert sys.prefix == sys.argv[1]
assert sys.version.split()[0] == sys.argv[2]
assert highspy.Highs().version() == sys.argv[3]
"#,
            ])
            .arg(prefix)
            .args([
                dependencies::version("python"),
                dependencies::version("highs"),
            ]),
        work,
        "Python import check",
    )
}

/// Called under the dependency installation lock. Build at the final physical
/// path because activation scripts and entry points can embed absolute paths.
pub(crate) fn setup(root: &Path, uv: &Path) -> Result<()> {
    let root = root.canonicalize()?;
    let base = root.join("python/bin/python3").canonicalize()?;
    let work = tempfile::tempdir_in(&root)?;
    if let Ok(env) = Python::load(&root, uv.to_owned())
        && check_imports(uv, env.prefix()?, work.path()).is_ok()
    {
        return Ok(());
    }
    let wheels = work.path().join("wheels");
    freeze(&root.join("wheelhouse"), &wheels, locked_wheels()?)?;
    let generation = tempfile::Builder::new()
        .prefix(".venv-")
        .tempdir_in(&root)?;
    let prefix = generation.path();
    let catalog = Catalog::locked()?;
    run(
        Command::new(uv)
            .args(["venv", "--quiet", "--python"])
            .arg(&base)
            .arg(prefix),
        work.path(),
        "create Python environment",
    )?;
    run(
        Command::new(uv)
            .args([
                "pip",
                "install",
                "--quiet",
                "--no-cache",
                "--no-index",
                "--no-deps",
                "--no-build",
                "--python",
            ])
            .arg(prefix.join("bin/python"))
            .args(catalog.wheels.iter().map(|w| wheels.join(&w.file))),
        work.path(),
        "install locked Python packages",
    )?;
    check_imports(uv, prefix, work.path())?;
    fs::write(prefix.join(MARKER), fingerprint(prefix, &base, &catalog)?)?;
    let link = work.path().join("venv");
    symlink(prefix.file_name().unwrap(), &link)?;
    seal(prefix)?;
    fs::rename(&link, root.join("venv"))?;
    let _ = generation.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Simulate setup output without downloading anything or requiring uv.
    struct Cache(tempfile::TempDir);

    impl Cache {
        fn new() -> Result<Self> {
            let cache = Self(tempfile::tempdir()?);
            let base = cache.0.path().join("python/bin/python3");
            fs::create_dir_all(base.parent().unwrap())?;
            fs::write(&base, "")?;
            fs::set_permissions(base, fs::Permissions::from_mode(0o555))?;
            Ok(cache)
        }

        fn publish(&self, name: &str) -> Result<()> {
            let root = self.0.path().canonicalize()?;
            let base = root.join("python/bin/python3");
            let prefix = root.join(name);
            let catalog = Catalog::locked()?;
            fs::create_dir_all(prefix.join("bin"))?;
            symlink(&base, prefix.join("bin/python"))?;
            fs::write(prefix.join("pyvenv.cfg"), "test")?;
            for wheel in &catalog.wheels {
                let package = wheel.file.split('-').next().unwrap();
                let dir = site(&prefix).join(format!("{package}-{}.dist-info", wheel.version()));
                fs::create_dir_all(&dir)?;
                fs::write(dir.join("METADATA"), wheel.version())?;
            }
            fs::create_dir(site(&prefix).join("highspy"))?;
            fs::write(prefix.join(MARKER), fingerprint(&prefix, &base, &catalog)?)?;
            seal(&prefix)?;
            symlink(name, root.join("next"))?;
            fs::rename(root.join("next"), root.join("venv"))?;
            Ok(())
        }

        fn load(&self) -> Result<Python> {
            Python::load(self.0.path(), self.0.path().join("missing-uv"))
        }
    }

    impl Drop for Cache {
        fn drop(&mut self) {
            fn unseal(path: &Path) {
                if path.is_symlink() || !path.is_dir() {
                    return;
                }
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
                for entry in fs::read_dir(path).unwrap() {
                    unseal(&entry.unwrap().path());
                }
            }
            unseal(self.0.path());
        }
    }

    #[test]
    fn concurrent_solves_pin_one_interpreter_across_setup() -> Result<()> {
        let cache = Cache::new()?;
        cache.publish(".venv-first")?;
        let first = cache.load()?;
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    assert_eq!(cache.load().unwrap().executable, first.executable);
                });
            }
        });
        cache.publish(".venv-second")?;
        assert_ne!(cache.load()?.executable, first.executable);
        assert!(first.executable.is_file());
        assert!(!cache.0.path().join("wheelhouse").exists());
        Ok(())
    }

    #[test]
    fn missing_or_damaged_environment_fails_without_installing() -> Result<()> {
        let cache = Cache::new()?;
        let rejected = || {
            let error = cache.load().err().expect("should require setup");
            assert!(error.to_string().contains("rift setup"));
        };
        rejected();
        assert!(!cache.0.path().join("venv").exists());
        cache.publish(".venv-test")?;
        let env = cache.load()?;
        let cfg = env.prefix()?.join("pyvenv.cfg");
        fs::set_permissions(&cfg, fs::Permissions::from_mode(0o600))?;
        rejected();
        fs::write(&cfg, "changed")?;
        seal(&cfg)?;
        rejected();
        assert_eq!(fs::read_to_string(cfg)?, "changed");

        cache.publish(".venv-other")?;
        let packages = site(cache.load()?.prefix()?);
        fs::set_permissions(&packages, fs::Permissions::from_mode(0o700))?;
        fs::remove_dir(packages.join("highspy"))?;
        seal(&packages)?;
        rejected();
        assert!(!cache.0.path().join("wheelhouse").exists());
        Ok(())
    }
}
