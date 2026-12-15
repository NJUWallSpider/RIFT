use crate::{config::SolveConfig, runtime::Clock};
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
            &paths.observer,
            &paths.workspace,
            &paths.artifacts,
        ] {
            DirBuilder::new().mode(0o700).create(path)?;
        }
        Ok(paths)
    }

    pub fn proof_research(&self) -> PathBuf {
        self.root.join("proof-agent/research.jsonl")
    }

    pub fn draft_receipts(&self) -> PathBuf {
        self.root.join("proof-agent/draft-receipts")
    }

    pub fn proof_workspace(&self) -> PathBuf {
        self.root.join("proof-agent/workspace")
    }

    pub fn proof_paths(&self) -> Result<Self> {
        let mut paths = self.clone();
        paths.root = self.root.join("proof-agent");
        paths.adaptive = paths.root.clone();
        paths.workspace = self.proof_workspace();
        for p in [&paths.root, &paths.workspace, &self.draft_receipts()] {
            DirBuilder::new().mode(0o700).create(p)?;
        }
        // The observer may start before the Proof conversation does.
        File::create_new(self.proof_research())?;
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
    #[serde(default)]
    pub relative_gap_decimal: Option<String>,
    #[serde(default)]
    pub proof_policy: Option<serde_json::Value>,
    pub controller: ControllerConfig,
    pub baseline: BaselineManifest,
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
    /// Cores for each of the Baseline and Adaptive lanes.
    pub threads: u32,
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
        model: &PreparedModel,
        config: &SolveConfig,
        baseline: BaselineManifest,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            rift_version: env!("CARGO_PKG_VERSION").into(),
            target: target(),
            session_id: session,
            model_name: Some(model.name.to_string()),
            relative_gap_decimal: config.settings.solver.gap_text.clone(),
            proof_policy: None,
            controller: ControllerConfig {
                model_id: model.id,
                objective_sense: model.sense,
                relative_gap_limit: config.gap_limit,
                time_limit_ms: config.budget.time_limit.as_nanos().div_ceil(1_000_000) as u64,
            },
            baseline,
            resources: ResourceManifest {
                threads: config.budget.threads,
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
    let id = ModelId(hash.finalize());
    let checker = SolutionChecker::new(&frozen)?;
    let metadata = checker.inspect(interrupted)?;
    write_json(
        &paths.input.join("model.meta.json"),
        &metadata.with_identity(id),
    )?;
    Ok(PreparedModel {
        id,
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

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic_write(path, |file| {
        serde_json::to_writer_pretty(&mut *file, value)?;
        file.write_all(b"\n")
    })
}

fn atomic_write(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<&File>) -> std::io::Result<()>,
) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp =
        NamedTempFile::new_in(parent).with_context(|| format!("write {}", path.display()))?;
    let mut buffer = BufWriter::new(temp.as_file());
    write(&mut buffer)?;
    buffer.flush()?;
    drop(buffer);
    temp.as_file().sync_data()?;
    temp.persist(path)?;
    Ok(())
}
