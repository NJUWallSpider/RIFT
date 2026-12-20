mod compare;
use super::{Environment, string};
use crate::{
    config::SolveConfig,
    runtime::{
        process::{ManagedProcess, capture},
        resources::{Resources, Role},
    },
    session::{self, SessionPaths},
};
use anyhow::{Context, Result, ensure};
use rift_core::{SessionId, event::ModelBinding, miplib::SolutionChecker};
use std::{
    env, fs,
    io::Seek,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

const TOOLCHAIN: &str = include_str!("../../../../../lean/lean-toolchain");
const LAKE_MANIFEST: &str = include_str!("../../../../../lean/lake-manifest.json");
pub(crate) const AGENT_API: &[(&str, &str)] = &[
    (
        "README.md",
        include_str!("../../../../../lean/agent/README.md"),
    ),
    (
        "BaseModel.lean",
        include_str!("../../../../../lean/agent/BaseModel.lean"),
    ),
    (
        "Proof.lean",
        include_str!("../../../../../lean/agent/Proof.lean"),
    ),
    (
        "Solve.lean",
        include_str!("../../../../../lean/agent/Solve.lean"),
    ),
    (
        "Ranged.lean",
        include_str!("../../../../../lean/agent/Ranged.lean"),
    ),
    (
        "Schedule.lean",
        include_str!("../../../../../lean/agent/Schedule.lean"),
    ),
];
const TOOLS: &[(&str, &str)] = &[
    (
        "Replay.lean",
        include_str!("../../../../../lean/Replay.lean"),
    ),
    ("solver.py", include_str!("../../../../../lean/solver.py")),
    ("bind.py", include_str!("../../../../../lean/bind.py")),
    (
        "Export.lean",
        include_str!("../../../../../lean/Export.lean"),
    ),
];

// Listed in dependency order for users of an external Mathlib cache.
const MODULES: &[(&str, &str)] = &[
    (
        "RIFT/Problem",
        include_str!("../../../../../lean/RIFT/Problem.lean"),
    ),
    (
        "RIFT/Relation",
        include_str!("../../../../../lean/RIFT/Relation.lean"),
    ),
    (
        "RIFT/Model",
        include_str!("../../../../../lean/RIFT/Model.lean"),
    ),
    (
        "RIFT/Semantics",
        include_str!("../../../../../lean/RIFT/Semantics.lean"),
    ),
    (
        "RIFT/Flatten",
        include_str!("../../../../../lean/RIFT/Flatten.lean"),
    ),
    (
        "RIFT/Validation",
        include_str!("../../../../../lean/RIFT/Validation.lean"),
    ),
    (
        "RIFT/Linear",
        include_str!("../../../../../lean/RIFT/Linear.lean"),
    ),
    (
        "RIFT/Wire",
        include_str!("../../../../../lean/RIFT/Wire.lean"),
    ),
    (
        "RIFT/Solver/Capture",
        include_str!("../../../../../lean/RIFT/Solver/Capture.lean"),
    ),
    (
        "RIFT/Solver/Result",
        include_str!("../../../../../lean/RIFT/Solver/Result.lean"),
    ),
    (
        "RIFT/Solver/HiGHS",
        include_str!("../../../../../lean/RIFT/Solver/HiGHS.lean"),
    ),
    (
        "RIFT/Solver/CPSAT",
        include_str!("../../../../../lean/RIFT/Solver/CPSAT.lean"),
    ),
    ("RIFT", include_str!("../../../../../lean/RIFT.lean")),
    (
        "RIFT/NativeChecks",
        include_str!("../../../../../lean/RIFT/NativeChecks.lean"),
    ),
];

fn library_hash() -> String {
    let mut hasher = blake3::Hasher::new();
    hasher
        .update(TOOLCHAIN.as_bytes())
        .update(LAKE_MANIFEST.as_bytes());
    for &(name, text) in MODULES.iter().chain(TOOLS) {
        hasher
            .update(name.as_bytes())
            .update(&[0])
            .update(text.as_bytes())
            .update(&[0]);
    }
    hasher.finalize().to_string()
}

fn lean_installation() -> Result<(PathBuf, PathBuf, PathBuf)> {
    let prefix = env::var_os("RIFT_LEAN_PREFIX")
        .map(PathBuf::from)
        .or_else(|| {
            let home = env::var_os("ELAN_HOME")
                .map(PathBuf::from)
                .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".elan")))?;
            Some(home.join("toolchains/leanprover--lean4---v4.36.0"))
        })
        .context("set RIFT_LEAN_PREFIX to the Lean 4.36.0 installation")?;
    let project = crate::config::data_dir()?.join("lean/4.36.0");
    let packages = env::var_os("RIFT_MATHLIB_PACKAGES")
        .map(PathBuf::from)
        .unwrap_or_else(|| project.join(".lake/packages"));
    ensure!(
        prefix.join("bin/lean").is_file()
            && packages
                .join("mathlib/.lake/build/lib/lean/Mathlib.olean")
                .is_file(),
        "Lean 4.36.0 and Mathlib required. Run lean/setup.sh or set RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES"
    );
    let prefix = prefix.canonicalize()?;
    let packages = packages.canonicalize()?;
    Ok((prefix, project, packages))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub(crate) enum Exporter {
    NativeLink,
    NativeCopy,
    Interpreter { reason: &'static str },
}

fn copy_exporter(mut source: fs::File, dest: &Path) -> Result<()> {
    // The source may be replaced by a concurrent reinstall. Copy and hash
    // the same open file, then read back the staged bytes before publication.
    let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().context("missing tool root")?)?;
    std::io::copy(&mut source, &mut tmp)?;
    source.rewind()?;
    tmp.rewind()?;
    let digest = |file: &mut fs::File| -> std::io::Result<_> {
        Ok(blake3::Hasher::new().update_reader(file)?.finalize())
    };
    ensure!(
        digest(&mut source)? == digest(tmp.as_file_mut())?,
        "native exporter copy failed integrity check"
    );
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o500))?;
    tmp.persist_noclobber(dest)?;
    Ok(())
}

fn pin_exporter(source: &Path, dest: &Path) -> Result<Exporter> {
    let metadata = source.symlink_metadata()?;
    ensure!(
        metadata.is_file() && metadata.mode() & 0o111 != 0 && metadata.len() != 0,
        "invalid native exporter: {}",
        source.display()
    );
    let file = fs::File::open(source)?;
    let same_file = |m: fs::Metadata| m.dev() == metadata.dev() && m.ino() == metadata.ino();
    ensure!(
        same_file(file.metadata()?),
        "native exporter changed while opening"
    );
    match fs::hard_link(source, dest) {
        Ok(()) => {
            ensure!(
                same_file(dest.symlink_metadata()?),
                "native exporter changed while linking"
            );
            Ok(Exporter::NativeLink)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e.into()),
        Err(e) => {
            copy_exporter(file, dest)
                .with_context(|| format!("copy native exporter after hard link failed ({e})"))?;
            Ok(Exporter::NativeCopy)
        }
    }
}

async fn stage_modules(
    prefix: &Path,
    project: &Path,
    packages: &Path,
    root: &Path,
    threads: u32,
) -> Result<(String, Exporter)> {
    let mut imports = vec![root.to_owned(), prefix.join("lib/lean")];
    for entry in fs::read_dir(packages)? {
        let lib = entry?.path().join(".lake/build/lib/lean");
        if lib.is_dir() {
            imports.push(lib);
        }
    }
    imports[2..].sort();
    // Resolve all pinned libraries before any Adaptive modules. The host omits "." entirely.
    imports.push(PathBuf::from("."));
    let imports = env::join_paths(imports)?
        .into_string()
        .ok()
        .context("non-UTF-8 Lean path")?;
    let built = project.join(".lake/build/lib/lean");
    let mut reuse = project.join(".rift-built").is_file()
        && project
            .join(".lake/packages")
            .canonicalize()
            .as_deref()
            .ok()
            == Some(packages);
    fs::create_dir_all(root.join("RIFT/Solver"))?;
    for &(name, contents) in MODULES {
        let source = format!("{name}.lean");
        let artifacts = ["olean", "olean.server", "olean.private", "ir", "ir.sig"]
            .map(|ext| format!("{name}.{ext}"));
        fs::write(root.join(&source), contents)?;
        // A changed dependency invalidates all downstream compiled modules.
        reuse &= fs::read_to_string(project.join(&source)).is_ok_and(|s| s == contents)
            && artifacts.iter().all(|file| built.join(file).is_file());
        if reuse {
            for file in &artifacts {
                fs::copy(built.join(file), root.join(file))?;
            }
        } else {
            let mut command = Command::new(prefix.join("bin/lean"));
            command
                .current_dir(root)
                .env("LEAN_PATH", &imports)
                .env("LEAN_NUM_THREADS", threads.to_string())
                .args(["-s", "131072", "-o", &artifacts[0], &source]);
            let (status, out, err) = capture(command, Duration::from_secs(180)).await?;
            ensure!(status.success(), "failed to precompile {name}: {out}{err}");
        }
        for file in std::iter::once(source).chain(artifacts) {
            fs::set_permissions(root.join(file), fs::Permissions::from_mode(0o444))?;
        }
    }
    // Never link native code from a submission or from a different library
    // build. The hard link pins this session's executable across reinstalls.
    let exporter = if !reuse {
        Exporter::Interpreter {
            reason: "library rebuilt",
        }
    } else if !project.join(".rift-native").is_file() {
        Exporter::Interpreter {
            reason: "native exporter not installed",
        }
    } else if fs::read_to_string(project.join("Export.lean"))?
        != include_str!("../../../../../lean/Export.lean")
    {
        Exporter::Interpreter {
            reason: "exporter source mismatch",
        }
    } else {
        let source = project.join(".lake/build/bin/rift-export");
        let dest = root
            .parent()
            .context("missing tool root")?
            .join("rift-export");
        tokio::task::spawn_blocking(move || pin_exporter(&source, &dest)).await??
    };
    Ok((imports, exporter))
}

impl Environment {
    pub(crate) async fn prepare_lean(
        &mut self,
        paths: &SessionPaths,
        config: &SolveConfig,
    ) -> Result<()> {
        let threads = config.budget.threads;
        let policy = &config.settings.adaptive.backends;
        let backends = [("highs", "highs"), ("cp-sat", "cpSat")]
            .into_iter()
            .filter_map(|(name, id)| {
                policy
                    .allows(name, config.settings.solver.backend)
                    .then_some(id)
            })
            .collect::<Vec<_>>()
            .join(",");
        let api = self.tools_root.join("api");
        fs::create_dir_all(&api)?;
        fs::create_dir_all(self.tools_root.join("solves"))?;
        for (folder, files) in [(&self.tools_root, TOOLS), (&api, AGENT_API)] {
            for &(name, content) in files {
                let dest = folder.join(name);
                fs::write(&dest, content)?;
                fs::set_permissions(dest, fs::Permissions::from_mode(0o444))?;
            }
        }
        self.environment.extend([
            ("RIFT_SOURCE".into(), string(&paths.model())?),
            ("RIFT_API".into(), string(&api)?),
            (
                "RIFT_SOLVER_ADAPTER".into(),
                string(&self.tools_root.join("solver.py"))?,
            ),
            ("RIFT_MODEL_BACKENDS".into(), backends),
            ("RIFT_SOLVER_THREADS".into(), threads.to_string()),
            (
                "RIFT_SOLVER_SERVICE".into(),
                string(&self.tools_root.join("solves"))?,
            ),
            (
                "RIFT_PROTOCOL_VERSION".into(),
                rift_core::protocol::PROTOCOL_VERSION.to_string(),
            ),
        ]);
        if crate::bootstrap::using_fixtures() && env::var_os("RIFT_LEAN_PREFIX").is_none() {
            return Ok(());
        }
        let (prefix, project, packages) = lean_installation()?;
        let (imports, exporter) = stage_modules(
            &prefix,
            &project,
            &packages,
            &self.tools_root.join("lean"),
            threads,
        )
        .await?;
        self.exporter = Some(exporter);
        self.access.insert(string(&prefix)?, "read");
        self.access.insert(string(&packages)?, "read");
        let path = format!("{}/bin:{}", string(&prefix)?, self.environment["PATH"]);
        self.environment.extend([
            ("PATH".into(), path),
            ("RIFT_LEAN_PREFIX".into(), string(&prefix)?),
            ("LEAN_PATH".into(), imports),
            ("LEAN_NUM_THREADS".into(), threads.to_string()),
            ("MATHLIB_SRC".into(), string(&packages.join("mathlib"))?),
        ]);
        Ok(())
    }

    pub(crate) fn replay(&self, session_id: SessionId) -> Result<Option<crate::proof::Replay>> {
        let Some(prefix) = self.environment.get("RIFT_LEAN_PREFIX") else {
            return Ok(None);
        };
        crate::proof::Replay::new(
            Path::new(prefix),
            self.tools_root.clone(),
            &self.environment["LEAN_PATH"],
            crate::proof::solver::Service::new(
                session_id,
                self.python.clone(),
                self.tools_root.clone(),
                self.environment["RIFT_MODEL_BACKENDS"].clone(),
                self.environment["RIFT_SOLVER_THREADS"].parse()?,
                library_hash(),
            ),
        )
        .map(Some)
    }

    pub(crate) async fn prepare_binding(
        &self,
        paths: &SessionPaths,
        session_id: SessionId,
        stop: &CancellationToken,
        resources: &Resources,
    ) -> Result<BindingWorker> {
        let prefix = self
            .environment
            .get("RIFT_LEAN_PREFIX")
            .context("Lean is not installed")?;
        let original = paths.bindings.join("original.jsonl");
        if !original.exists() {
            let model = paths.model();
            let reference = original.clone();
            let stop = stop.clone();
            tokio::task::spawn_blocking(move || {
                let mut exact =
                    SolutionChecker::new(&model)?.exact_model(|| stop.is_cancelled())?;
                session::atomic_write(&reference, |file| {
                    std::io::copy(&mut exact, file).map(|_| ())
                })
            })
            .await??;
        }
        let dir = tempfile::Builder::new()
            .prefix(".binding-")
            .tempdir_in(&paths.bindings)?;
        let manifest: serde_json::Value = serde_json::from_str(LAKE_MANIFEST)?;
        let mathlib = manifest["packages"]
            .as_array()
            .context("Lake packages")?
            .iter()
            .find(|pkg| pkg["name"] == "mathlib")
            .and_then(|pkg| pkg["rev"].as_str())
            .context("Mathlib revision")?;
        let mut command = Command::new(&self.base_python);
        command
            .current_dir(dir.path())
            .env_clear()
            .env("RIFT_LEAN_PREFIX", prefix)
            .env("LEAN_PATH", &self.environment["LEAN_PATH"])
            .env("LEAN_NUM_THREADS", &self.environment["LEAN_NUM_THREADS"])
            .env("RIFT_SESSION_ID", session_id.to_string())
            .env("RIFT_MODEL_ID", &self.environment["RIFT_MODEL_ID"])
            .env("RIFT_TOOLCHAIN", TOOLCHAIN.trim())
            .env("RIFT_LIBRARY_HASH", library_hash())
            .env("RIFT_MATHLIB_REVISION", mathlib)
            .arg("-I")
            .arg(self.tools_root.join("bind.py"))
            .arg("--prepare")
            .arg(&original)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(dir.path().join("host.log"))?);
        Ok(BindingWorker {
            process: resources.spawn(command, Role::Adaptive)?,
            dir,
            original,
        })
    }
}

/// Single submission only. Dropping an idle worker also kills its sandboxed
/// children and removes the unpublished directory.
pub(crate) struct BindingWorker {
    process: ManagedProcess,
    dir: tempfile::TempDir,
    original: PathBuf,
}

impl BindingWorker {
    pub(crate) async fn check(mut self, binding: &ModelBinding, archive: &Path) -> Result<String> {
        let revision = self.original.with_file_name(binding.revision.to_string());
        let result = tokio::time::timeout(Duration::from_secs(420), self.run(binding, archive))
            .await
            .context("binding timed out")?;
        ensure!(!revision.exists(), "binding revision already exists");
        fs::rename(self.dir.path(), revision)?;
        result
    }

    async fn run(&mut self, binding: &ModelBinding, archive: &Path) -> Result<String> {
        let child = &mut self.process.child;
        let mut input = child.stdin.take().context("binding stdin")?;
        let mut lines = BufReader::new(child.stdout.take().context("binding stdout")?).lines();
        let request = (
            archive,
            &binding.module,
            &binding.declaration,
            binding.revision,
            binding.snapshot.to_string(),
        );
        let mut message = serde_json::to_vec(&request)?;
        message.push(b'\n');
        input.write_all(&message).await?;
        let mut line = lines.next_line().await?.context("binding worker exited")?;
        if line == "COMPARE" {
            let original = self.original.clone();
            let expanded = self.dir.path().join("expanded.jsonl");
            let reply = tokio::task::spawn_blocking(move || {
                let mut bytes = serde_json::to_vec(&compare::match_files(&original, &expanded))?;
                bytes.push(b'\n');
                Ok::<_, serde_json::Error>(bytes)
            })
            .await??;
            input.write_all(&reply).await?;
            line = lines
                .next_line()
                .await?
                .context("missing binding verdict")?;
        }
        drop(input);
        let mut detail = line;
        while let Some(next) = lines.next_line().await? {
            detail.push('\n');
            detail.push_str(&next);
        }
        let status = self.process.wait().await?;
        ensure!(status.success() && detail.starts_with("PASS:"), "{detail}");
        Ok(detail)
    }
}

#[test]
fn native_exporter_is_pinned_without_overwriting_other_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("installed");
    let link = dir.path().join("link");
    let copy = dir.path().join("copy");
    fs::write(&src, b"trusted exporter")?;
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700))?;
    assert_eq!(pin_exporter(&src, &link)?, Exporter::NativeLink);
    assert_eq!(src.metadata()?.ino(), link.metadata()?.ino());
    copy_exporter(fs::File::open(&src)?, &copy)?;
    assert_ne!(src.metadata()?.ino(), copy.metadata()?.ino());
    assert_eq!(copy.metadata()?.mode() & 0o777, 0o500);
    fs::remove_file(&src)?;
    fs::write(&src, b"new version")?;
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700))?;
    assert!(pin_exporter(&src, &link).is_err());
    assert!(copy_exporter(fs::File::open(&src)?, &copy).is_err());
    assert_eq!(fs::read(&link)?, b"trusted exporter");
    assert_eq!(fs::read(&copy)?, b"trusted exporter");
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&src, &alias)?;
    let dest = dir.path().join("invalid");
    assert!(pin_exporter(&alias, &dest).is_err());
    // Simulate a truncated copy. Readback must fail before publication.
    let mut short = fs::File::open(&src)?;
    short.seek_relative(1)?;
    assert!(copy_exporter(short, &dest).is_err());
    assert!(!dest.exists());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn native_exporter_survives_cross_device_staging() -> Result<()> {
    let dest = tempfile::tempdir()?;
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        return Ok(());
    };
    if other.path().metadata()?.dev() == dest.path().metadata()?.dev() {
        return Ok(());
    }
    let src = other.path().join("installed");
    let staged = dest.path().join("rift-export");
    fs::write(&src, b"native exporter")?;
    fs::set_permissions(&src, fs::Permissions::from_mode(0o700))?;
    assert_eq!(pin_exporter(&src, &staged)?, Exporter::NativeCopy);
    assert_eq!(fs::read(&staged)?, fs::read(&src)?);
    Ok(())
}

#[tokio::test]
#[ignore = "requires Lean 4.36.0 and cached Mathlib"]
async fn staged_library_compiles_models_and_proofs() -> Result<()> {
    let (prefix, project, packages) = lean_installation()?;
    let work = tempfile::tempdir()?;
    let root = work.path().join("tools/lean");
    let (imports, _) = stage_modules(&prefix, &project, &packages, &root, 2).await?;
    for &(name, _) in MODULES {
        for ext in ["lean", "olean", "ir"] {
            assert!(
                root.join(format!("{name}.{ext}"))
                    .metadata()?
                    .permissions()
                    .readonly()
            );
        }
    }
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lean/tests");
    for name in ["Demand", "First", "Proofs"] {
        let file = format!("{name}.lean");
        fs::copy(tests.join(&file), work.path().join(&file))?;
        let mut cmd = Command::new(prefix.join("bin/lean"));
        cmd.current_dir(work.path())
            .env("LEAN_PATH", &imports)
            .args(["-o", &format!("{name}.olean"), &file]);
        let (status, out, err) = capture(cmd, Duration::from_secs(120)).await?;
        ensure!(status.success(), "{name}: {out}{err}");
    }
    Ok(())
}
