use super::{Environment, string};
use crate::{
    config::SolveConfig,
    runtime::{
        process::ManagedProcess,
        resources::{Resources, Role},
    },
    session::{self, SessionPaths},
};
use anyhow::{Context, Result, ensure};
use rift_core::{SessionId, event::ModelBinding, miplib::SolutionChecker};
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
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
const EXPORT: &str = include_str!("../../../../../lean/Export.lean");
const LAKEFILE: &str = include_str!("../../../../../lean/lakefile.toml");
const MATHLIB_ROOTS: &str = include_str!("../../../../../lean/mathlib-roots");
const TOOLS: &[(&str, &str)] = &[
    (
        "Replay.lean",
        include_str!("../../../../../lean/Replay.lean"),
    ),
    ("solver.py", include_str!("../../../../../lean/solver.py")),
    ("bind.py", include_str!("../../../../../lean/bind.py")),
    (
        "mathlib_cache.py",
        include_str!("../../../../../lean/mathlib_cache.py"),
    ),
];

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
        .update(LAKE_MANIFEST.as_bytes())
        .update(MATHLIB_ROOTS.as_bytes())
        .update(EXPORT.as_bytes())
        .update(LAKEFILE.as_bytes());
    for &(name, text) in MODULES.iter().chain(TOOLS) {
        hasher
            .update(name.as_bytes())
            .update(&[0])
            .update(text.as_bytes())
            .update(&[0]);
    }
    hasher.finalize().to_string()
}

const ARTIFACTS: [&str; 5] = ["olean", "olean.server", "olean.private", "ir", "ir.sig"];

fn check_executable(path: &Path) -> Result<()> {
    let meta = path
        .metadata()
        .with_context(|| format!("missing {}", path.display()))?;
    ensure!(
        meta.is_file() && meta.len() > 0 && meta.permissions().mode() & 0o111 != 0,
        "invalid executable {}",
        path.display()
    );
    Ok(())
}

fn installed_exporter(project: &Path) -> Result<PathBuf> {
    let marker =
        fs::read_to_string(project.join(".rift-built")).context("missing Lean setup marker")?;
    let hash = marker.trim();
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid Lean setup marker"
    );
    let binary = project.join("native").join(hash).join("rift-export");
    check_executable(&binary)?;
    ensure!(
        crate::proof::solver::sha(&binary)? == hash,
        "native exporter checksum mismatch"
    );
    Ok(binary)
}

struct Installation {
    prefix: PathBuf,
    project: PathBuf,
    packages: PathBuf,
    exporter: PathBuf,
}

fn toolchain() -> Result<PathBuf> {
    let prefix = env::var_os("RIFT_LEAN_PREFIX")
        .map(PathBuf::from)
        .or_else(|| {
            let home = crate::bootstrap::private_elan()
                .ok()
                .filter(|p| p.join("bin/lake").is_file())
                .or_else(|| env::var_os("ELAN_HOME").map(PathBuf::from))
                .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".elan")))?;
            Some(home.join("toolchains/leanprover--lean4---v4.36.0"))
        })
        .context("set RIFT_LEAN_PREFIX to the Lean 4.36.0 installation")?;
    let linker = if cfg!(target_os = "macos") {
        "ld64.lld"
    } else {
        "ld.lld"
    };
    for tool in ["lean", "leanc", "clang", linker] {
        check_executable(&prefix.join("bin").join(tool))?;
    }
    Ok(prefix)
}

fn mathlib_packages(project: &Path) -> Result<PathBuf> {
    let packages = project.join(".lake/packages").canonicalize()?;
    if let Some(path) = env::var_os("RIFT_MATHLIB_PACKAGES") {
        ensure!(
            PathBuf::from(path).canonicalize()? == packages,
            "RIFT_MATHLIB_PACKAGES must match the packages used during setup"
        );
    }
    let mathlib = packages.join("mathlib/.lake/build/lib/lean");
    ensure!(
        !project.join(".rift-cache-pending").exists()
            && MATHLIB_ROOTS.lines().all(|name| mathlib
                .join(name.replace('.', "/"))
                .with_extension("olean")
                .is_file()),
        "missing Mathlib imports, run rift setup"
    );
    Ok(packages)
}

fn library(project: &Path) -> Result<()> {
    let built = project.join(".lake/build/lib/lean");
    for (name, text) in [
        ("lean-toolchain", TOOLCHAIN),
        ("lake-manifest.json", LAKE_MANIFEST),
        ("lakefile.toml", LAKEFILE),
        ("Export.lean", EXPORT),
        ("mathlib-roots", MATHLIB_ROOTS),
        ("solver.py", include_str!("../../../../../lean/solver.py")),
    ] {
        ensure!(
            fs::read_to_string(project.join(name)).is_ok_and(|s| s == text),
            "missing or outdated {name}"
        );
    }
    for &(name, text) in MODULES {
        ensure!(
            fs::read_to_string(project.join(format!("{name}.lean"))).is_ok_and(|s| s == text),
            "missing or outdated {name}.lean"
        );
        for ext in ARTIFACTS {
            ensure!(
                built.join(format!("{name}.{ext}")).is_file(),
                "missing {name}.{ext}"
            );
        }
    }
    Ok(())
}

/// Check each component independently so a missing compiler never hides a
/// missing exporter or an incompatible project when reporting diagnostics.
pub(crate) struct LeanChecks {
    pub toolchain: Result<PathBuf>,
    pub exporter: Result<PathBuf>,
    pub mathlib: Result<PathBuf>,
    pub library: Result<()>,
}

impl LeanChecks {
    pub fn inspect(project: &Path) -> Self {
        Self {
            toolchain: toolchain(),
            exporter: installed_exporter(project),
            mathlib: mathlib_packages(project),
            library: library(project),
        }
    }

    pub fn ready(&self) -> bool {
        self.toolchain.is_ok()
            && self.exporter.is_ok()
            && self.mathlib.is_ok()
            && self.library.is_ok()
    }
}

fn lean_installation() -> Result<Installation> {
    let project = crate::config::data_dir()?.join("lean/4.36.0");
    let checks = LeanChecks::inspect(&project);
    let prefix = checks.toolchain?;
    let exporter = checks.exporter?;
    let packages = checks.mathlib?;
    checks.library?;
    Ok(Installation {
        prefix: prefix.canonicalize()?,
        project,
        packages,
        exporter,
    })
}

fn stage_modules(
    prefix: &Path,
    project: &Path,
    packages: &Path,
    root: &Path,
    stop: &CancellationToken,
) -> Result<String> {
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
    // Only expose the RIFT library, never Lake's Export module or other build outputs.
    fs::create_dir_all(root.join("RIFT/Solver"))?;
    for &(name, contents) in MODULES {
        let source = root.join(format!("{name}.lean"));
        fs::write(&source, contents)?;
        fs::set_permissions(source, fs::Permissions::from_mode(0o444))?;
        for ext in ARTIFACTS {
            ensure!(!stop.is_cancelled(), "Lean staging cancelled");
            let file = format!("{name}.{ext}");
            let dest = root.join(&file);
            fs::copy(built.join(file), &dest)?;
            fs::set_permissions(dest, fs::Permissions::from_mode(0o444))?;
        }
    }
    Ok(imports)
}

/// Staging uses only the pinned installation and the new session directory.
/// It can run before the input model, Python or the Agent sandbox are ready.
pub(super) struct LeanWorkspace {
    installed: Option<(Installation, String)>,
}

impl LeanWorkspace {
    pub(super) fn stage(root: &Path, stop: &CancellationToken) -> Result<Self> {
        ensure!(!stop.is_cancelled(), "Lean staging cancelled");
        let api = root.join("api");
        fs::create_dir_all(&api)?;
        fs::create_dir_all(root.join("solves"))?;
        for (folder, files) in [(root, TOOLS), (api.as_path(), AGENT_API)] {
            for &(name, content) in files {
                let dest = folder.join(name);
                fs::write(&dest, content)?;
                fs::set_permissions(dest, fs::Permissions::from_mode(0o444))?;
            }
        }
        if crate::bootstrap::using_fixtures() && env::var_os("RIFT_LEAN_PREFIX").is_none() {
            return Ok(Self { installed: None });
        }
        let installation = lean_installation()?;
        let imports = stage_modules(
            &installation.prefix,
            &installation.project,
            &installation.packages,
            &root.join("lean"),
            stop,
        )?;
        Ok(Self {
            installed: Some((installation, imports)),
        })
    }
}

impl Environment {
    /// Only the compiled modules installed by stage_modules. Proof goals and
    /// solver receipts live alongside them and must survive finalization.
    pub(crate) fn staged_modules() -> impl Iterator<Item = PathBuf> {
        MODULES.iter().flat_map(|(name, _)| {
            ARTIFACTS.map(|ext| PathBuf::from(format!("tools/lean/{name}.{ext}")))
        })
    }

    pub(crate) fn check_lean() -> Result<()> {
        lean_installation()
            .map(|_| ())
            .context("native Lean installation required, run rift setup")
    }

    pub(crate) async fn setup_lean() -> Result<()> {
        let source = tempfile::tempdir()?;
        let dir = source.path();
        fs::create_dir_all(dir.join("RIFT/Solver"))?;
        for &(name, text) in MODULES {
            fs::write(dir.join(format!("{name}.lean")), text)?;
        }
        for (name, text) in [
            ("setup.sh", include_str!("../../../../../lean/setup.sh")),
            ("mathlib-roots", MATHLIB_ROOTS),
            ("lean-toolchain", TOOLCHAIN),
            ("lake-manifest.json", LAKE_MANIFEST),
            ("lakefile.toml", LAKEFILE),
            ("Export.lean", EXPORT),
            ("solver.py", include_str!("../../../../../lean/solver.py")),
        ] {
            fs::write(dir.join(name), text)?;
        }
        let root = crate::bootstrap::private_elan()?;
        let mut cmd = Command::new("sh");
        if root.join("bin/lake").is_file() && env::var_os("RIFT_LEAN_PREFIX").is_none() {
            cmd.env("ELAN_HOME", &root);
        }
        let status = cmd
            .arg(dir.join("setup.sh"))
            .env("RIFT_DATA_DIR", crate::config::data_dir()?)
            .kill_on_drop(true)
            .status()
            .await?;
        ensure!(status.success(), "native Lean setup failed ({status})");
        Self::check_lean()
    }

    pub(super) fn attach_lean(
        &mut self,
        config: &SolveConfig,
        workspace: LeanWorkspace,
    ) -> Result<()> {
        let threads = config.budget.adaptive_threads;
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
        self.environment.extend([
            ("RIFT_API".into(), string(&api)?),
            (
                "RIFT_SOLVER_ADAPTER".into(),
                string(&self.tools_root.join("solver.py"))?,
            ),
            ("RIFT_MODEL_BACKENDS".into(), backends),
            (
                "RIFT_SOLVER_SERVICE".into(),
                string(&self.tools_root.join("solves"))?,
            ),
            (
                "RIFT_PROTOCOL_VERSION".into(),
                rift_core::protocol::PROTOCOL_VERSION.to_string(),
            ),
        ]);
        let Some((
            Installation {
                prefix,
                packages,
                exporter,
                ..
            },
            imports,
        )) = workspace.installed
        else {
            return Ok(());
        };
        self.exporter = Some(exporter);
        self.access.insert(string(&prefix)?, "read");
        self.access.insert(string(&packages)?, "read");
        for name in ["import-requests", "import-replies", "import-pending"] {
            fs::create_dir_all(self.tools_root.join(name))?;
        }
        self.access
            .insert(string(&self.tools_root.join("import-requests"))?, "write");
        let bin = self.tools_root.join("bin");
        let launcher = bin.join("lean");
        fs::write(
            &launcher,
            r#"#!/bin/sh
exec "$RIFT_PYTHON" -I -B "$RIFT_API/../mathlib_cache.py" agent "$@"
"#,
        )?;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o555))?;
        // Keep the managed lean launcher ahead of the real toolchain.
        let (_, rest) = self.environment["PATH"]
            .split_once(':')
            .context("missing agent PATH")?;
        let path = format!("{}:{}/bin:{rest}", string(&bin)?, string(&prefix)?);
        self.environment.extend([
            ("PATH".into(), path),
            ("RIFT_LEAN_PREFIX".into(), string(&prefix)?),
            ("LEAN_PATH".into(), imports),
            ("LEAN_NUM_THREADS".into(), threads.to_string()),
            ("MATHLIB_SRC".into(), string(&packages.join("mathlib"))?),
        ]);
        Ok(())
    }

    pub(crate) fn start_imports(&self, resources: &Resources) -> Result<ManagedProcess> {
        let log = fs::File::create(self.tools_root.join("imports.log"))?;
        let mut command = Command::new(&self.base_python);
        command
            .env_clear()
            .env("LEAN_NUM_THREADS", &self.environment["LEAN_NUM_THREADS"])
            .args(["-I", "-B"])
            .arg(self.tools_root.join("mathlib_cache.py"))
            .arg("serve")
            .arg(crate::config::data_dir()?.join("lean/4.36.0"))
            .arg(&self.environment["RIFT_LEAN_PREFIX"])
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        #[cfg(target_os = "linux")]
        command.env("RIFT_BWRAP", crate::bootstrap::bubblewrap());
        resources.spawn(command, Role::Adaptive)
    }

    /// Results have already been published. Cache misses cannot change the verdict.
    pub(crate) async fn finish_imports(
        root: &Path,
        python: &Path,
        lang: crate::tui::Lang,
    ) -> Result<()> {
        let tools = root.join("tools");
        if std::env::var_os("RIFT_MATHLIB_POSTFETCH").as_deref() == Some("0".as_ref())
            || !tools.join("import-pending").is_dir()
            || fs::read_dir(tools.join("import-pending"))?.next().is_none()
        {
            return Ok(());
        }
        eprintln!("{}", lang.pick(
            "Result saved. Refreshing the Mathlib cache for pending modules (up to 120 s). Set RIFT_MATHLIB_POSTFETCH=0 to skip future downloads.",
            "结果已保存。正在为待处理模块回填 Mathlib 缓存（最多 120 秒）。设置 RIFT_MATHLIB_POSTFETCH=0 可跳过后续下载。"
        ));
        let installation = lean_installation()?;
        let log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(tools.join("imports.log"))?;
        let mut command = Command::new(python);
        command
            .args(["-I", "-B"])
            .arg(tools.join("mathlib_cache.py"))
            .arg("finish")
            .arg(installation.project)
            .arg(installation.prefix)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        let mut process = ManagedProcess::spawn(command)?;
        let status = tokio::time::timeout(Duration::from_secs(120), process.wait())
            .await
            .context(lang.pick("Mathlib refresh timed out", "Mathlib 缓存回填超时"))??;
        ensure!(
            status.success(),
            "{}",
            lang.pick("See tools/imports.log", "请查看 tools/imports.log")
        );
        Ok(())
    }

    pub(crate) fn replay(&self, session_id: SessionId) -> Result<Option<crate::proof::Replay>> {
        let Some(prefix) = self.environment.get("RIFT_LEAN_PREFIX") else {
            return Ok(None);
        };
        crate::proof::Replay::new(
            Path::new(prefix),
            self.exporter.clone().context("missing native exporter")?,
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
            .env(
                "RIFT_EXPORT_BIN",
                self.exporter.as_ref().context("missing native exporter")?,
            )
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
        #[cfg(target_os = "linux")]
        command.env("RIFT_BWRAP", crate::bootstrap::bubblewrap());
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
        // A worker that failed before the request may already have sent FAIL.
        let sent = input.write_all(&message).await;
        drop(input);
        let mut detail = lines
            .next_line()
            .await?
            .context("binding worker exited, see host.log")?;
        while let Some(next) = lines.next_line().await? {
            detail.push('\n');
            detail.push_str(&next);
        }
        let status = self.process.wait().await?;
        ensure!(status.success() && detail.starts_with("PASS:"), "{detail}");
        sent?;
        Ok(detail)
    }
}

#[test]
fn native_exporter_requires_a_complete_setup() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path();
    let marker = project.join(".rift-built");
    assert!(installed_exporter(project).is_err());
    fs::write(&marker, "")?;
    assert!(installed_exporter(project).is_err());
    let binary = project.join("binary");
    fs::write(&binary, "exporter")?;
    let hash = crate::proof::solver::sha(&binary)?;
    fs::write(&marker, &hash)?;
    let installed = project.join("native").join(hash).join("rift-export");
    assert!(installed_exporter(project).is_err());
    fs::create_dir_all(installed.parent().unwrap())?;
    fs::rename(binary, &installed)?;
    assert!(installed_exporter(project).is_err());
    fs::set_permissions(&installed, fs::Permissions::from_mode(0o700))?;
    assert_eq!(installed_exporter(project)?, installed);
    fs::write(&installed, "replaced")?;
    assert!(installed_exporter(project).is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "requires Lean 4.36.0 and cached Mathlib"]
async fn staged_library_compiles_models_and_proofs() -> Result<()> {
    let Installation {
        prefix,
        project,
        packages,
        ..
    } = lean_installation()?;
    let work = tempfile::tempdir()?;
    let root = work.path().join("tools/lean");
    let imports = stage_modules(
        &prefix,
        &project,
        &packages,
        &root,
        &CancellationToken::new(),
    )?;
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
        let (status, out, err) =
            crate::runtime::process::capture(cmd, Duration::from_secs(120)).await?;
        ensure!(status.success(), "{name}: {out}{err}");
    }
    Ok(())
}
