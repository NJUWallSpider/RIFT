use crate::{
    config::SolveConfig,
    runtime::{Clock, resources::LaneCgroups},
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ModelId, SCHEMA_VERSION, SessionId, bounds::ObjectiveSense, miplib::SolutionChecker,
    state::ControllerConfig,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{DirBuilder, File, Permissions},
    io::{BufWriter, Read, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct SessionPaths {
    pub root: PathBuf,
    pub input: PathBuf,
    pub baseline: PathBuf,
    pub adaptive: PathBuf,
    pub bindings: PathBuf,
    pub observer: PathBuf,
    pub workspace: PathBuf,
    pub artifacts: PathBuf,
    compressed_model: bool,
}

impl SessionPaths {
    pub fn create(data_dir: &Path, id: SessionId, compressed_model: bool) -> Result<Self> {
        let runs = data_dir.join("runs");
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&runs)?;
        let root = runs.canonicalize()?.join(id.to_string());
        DirBuilder::new().mode(0o700).create(&root)?;
        let paths = Self {
            input: root.join("input"),
            baseline: root.join("baseline"),
            adaptive: root.join("adaptive"),
            bindings: root.join("bindings"),
            observer: root.join("observer"),
            workspace: root.join("adaptive").join("workspace"),
            artifacts: root.join("artifacts"),
            root,
            compressed_model,
        };
        for path in [
            &paths.input,
            &paths.baseline,
            &paths.adaptive,
            &paths.bindings,
            &paths.observer,
            &paths.workspace,
            &paths.artifacts,
        ] {
            DirBuilder::new().mode(0o700).create(path)?;
        }
        Ok(paths)
    }

    pub fn model(&self) -> PathBuf {
        self.input.join(if self.compressed_model {
            "model.mps.gz"
        } else {
            "model.mps"
        })
    }

    pub fn status(&self) -> PathBuf {
        self.input.join("status.json")
    }

    #[cfg(target_os = "linux")]
    pub fn report_mailbox(&self) -> PathBuf {
        self.adaptive.join("reports")
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub rift_version: String,
    pub target: String,
    pub session_id: SessionId,
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_unix_ms: Option<u64>,
    pub controller: ControllerConfig,
    pub baseline: Option<BaselineManifest>,
    pub resources: ResourceManifest,
    #[serde(default)]
    pub adaptive: Option<AdaptiveManifest>,
    #[serde(default)]
    pub observer: Option<ObserverManifest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BaselineManifest {
    pub name: String,
    pub version: String,
    pub worker_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_hash: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ResourceManifest {
    /// Baseline core count, also the per-lane count in a legacy symmetric run.
    pub threads: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_threads: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_threads: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_cgroups: Option<LaneCgroups>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_limit_mib: Option<std::num::NonZeroU32>,
    /// `cgroup`, `affinity` or `none`.
    pub enforcement: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AdaptiveManifest {
    pub codex_version: String,
    pub model: Option<String>,
    pub effort: String,
    pub backend_policy: crate::config::BackendPolicy,
    // Historical manifests may record policies that are no longer configurable.
    pub network_policy: String,
    pub prompt_hash: String,
    #[serde(default)]
    pub environment: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ObserverManifest {
    pub model: Option<String>,
    pub effort: String,
    pub delay_seconds: u64,
    pub prompt_hash: String,
}

impl Manifest {
    pub fn new(
        session: SessionId,
        started_at_unix_ms: u64,
        model: &PreparedModel,
        config: &SolveConfig,
        baseline: Option<BaselineManifest>,
    ) -> Self {
        Self {
            schema_version: rift_core::result::schema_version(config.settings.solver.no_baseline),
            rift_version: env!("CARGO_PKG_VERSION").into(),
            target: target(),
            session_id: session,
            started_at_unix_ms: Some(started_at_unix_ms),
            model_name: Some(model.name.to_string()),
            controller: ControllerConfig {
                no_baseline: config.settings.solver.no_baseline,
                no_verify: config.settings.solver.no_verify,
                model_id: model.id,
                objective_sense: model.sense,
                relative_gap_limit: config.gap_limit,
                time_limit_ms: config.budget.time_limit.as_millis() as u64,
            },
            baseline,
            resources: ResourceManifest {
                threads: if config.settings.solver.no_baseline {
                    config.budget.adaptive_threads
                } else {
                    config.budget.baseline_threads
                },
                baseline_threads: (config.budget.baseline_threads
                    != config.budget.adaptive_threads)
                    .then_some(config.budget.baseline_threads),
                adaptive_threads: (config.budget.baseline_threads
                    != config.budget.adaptive_threads)
                    .then_some(config.budget.adaptive_threads),
                lane_cgroups: None,
                memory_limit_mib: config.budget.memory_limit_mib,
                enforcement: "none".into(),
            },
            adaptive: None,
            observer: None,
        }
    }
}

pub fn target() -> String {
    let platform = if cfg!(target_os = "macos") {
        "apple-darwin"
    } else if cfg!(target_env = "musl") {
        "unknown-linux-musl"
    } else {
        "unknown-linux-gnu"
    };
    format!("{}-{platform}", std::env::consts::ARCH)
}

pub struct PreparedModel {
    pub id: ModelId,
    pub name: Box<str>,
    pub summary: serde_json::Value,
    pub sense: ObjectiveSense,
    pub checker: SolutionChecker,
}

pub fn prepare_model(
    source: &Path,
    paths: &SessionPaths,
    clock: Clock,
    cancelled: &CancellationToken,
) -> Result<PreparedModel> {
    let interrupted = || clock.expired() || cancelled.is_cancelled();
    let mut source = File::open(source).with_context(|| format!("open {}", source.display()))?;
    let metadata = source.metadata()?;
    ensure!(metadata.is_file(), "MPS input must be a regular file");
    let mut file = NamedTempFile::new_in(&paths.input)?;
    let mut buffer = vec![0; 256 * 1024];
    let mut hash = blake3::Hasher::new();
    loop {
        ensure!(!interrupted(), "model preparation interrupted");
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        file.write_all(&buffer[..count])?;
        hash.update(&buffer[..count]);
    }
    file.as_file().sync_data()?;
    file.as_file()
        .set_permissions(Permissions::from_mode(0o400))?;
    let frozen = paths.model();
    file.persist_noclobber(&frozen)?;
    let metadata_len = hash.count();
    let id = ModelId(hash.finalize());
    let checker = SolutionChecker::new(&frozen)?;
    let metadata = checker.inspect(interrupted)?;
    write_json(
        &paths.input.join("model.meta.json"),
        &metadata.with_identity(id),
    )?;
    Ok(PreparedModel {
        id,
        summary: serde_json::json!({
            "schema_version": SCHEMA_VERSION,
            "model_hash": id,
            "name": metadata.name,
            "objective_sense": metadata.objective_sense,
            "objective_offset": metadata.objective_offset,
            "num_rows": metadata.num_rows,
            "num_columns": metadata.num_columns,
            "num_nonzeros": metadata.num_nonzeros,
            "input_bytes": metadata_len,
        }),
        name: metadata.name,
        sense: metadata.objective_sense,
        checker,
    })
}

pub fn write_config(paths: &SessionPaths, config: &SolveConfig) -> Result<()> {
    let effective = toml::to_string_pretty(&config.settings)?;
    atomic_write(&paths.root.join("config.toml"), |file| {
        file.write_all(effective.as_bytes())
    })
}

/// Validate the extra copy before provisioning and again at publication time.
/// Publication still handles I/O errors after this non-mutating check.
pub fn check_export(model: &Path, path: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let check = || -> Result<()> {
        ensure!(
            path.file_name().is_some() && !path.as_os_str().as_encoded_bytes().ends_with(b"/"),
            "expected a file name"
        );
        let parent = parent_directory(path);
        ensure!(parent.metadata()?.is_dir(), "parent is not a directory");
        use rustix::fs::{Access, access};
        access(parent, Access::WRITE_OK | Access::EXEC_OK)?;
        match path.metadata() {
            Ok(dest) => {
                ensure!(dest.is_file(), "destination is not a regular file");
                let input = model.metadata()?;
                ensure!(
                    (dest.dev(), dest.ino()) != (input.dev(), input.ino()),
                    "destination refers to the input model"
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => {}
            Err(e) => return Err(e.into()),
        }
        Ok(())
    };
    check().with_context(|| format!("--output {}", path.display()))
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic_write(path, |file| {
        serde_json::to_writer_pretty(&mut *file, value)?;
        file.write_all(b"\n")
    })
}

pub(crate) fn atomic_write(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<&File>) -> std::io::Result<()>,
) -> Result<()> {
    let parent = parent_directory(path);
    let temp =
        NamedTempFile::new_in(parent).with_context(|| format!("write {}", path.display()))?;
    let mut buffer = BufWriter::new(temp.as_file());
    write(&mut buffer)?;
    buffer.flush()?;
    drop(buffer);
    temp.as_file().sync_data()?;
    temp.persist(path)
        .with_context(|| format!("publish {}", path.display()))?;
    Ok(())
}
