mod discovery;

pub(crate) use discovery::{LocalSolver, discover};

use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    config::{Backend, ResourceBudget},
    framing,
    runtime::{
        EventSink, SessionFinalizing,
        process::ManagedProcess,
        resources::{Resources, Role},
    },
    session::{BaselineManifest, SessionPaths},
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    ClaimId,
    claim::{Claim, ClaimDisposition, TrustLevel},
    dependencies,
    event::{Event, Lane, LaneExit, LaneExitKind},
    protocol::{PROTOCOL_VERSION, WorkerMessage, WorkerStatus},
    state::{SessionPhase, SolveSnapshot},
};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{oneshot, watch},
};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub struct Worker {
    pub path: PathBuf,
    pub manifest: BaselineManifest,
    pub(crate) injections: Option<watch::Receiver<SolveSnapshot>>,
    pub(crate) display: Option<Arc<crate::tui::History>>,
    library: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Probe {
    backend: String,
    version: String,
    protocol_version: u32,
    library_hash: Option<String>,
}

impl Worker {
    pub async fn probe(backend: Backend) -> Result<Self> {
        let local = if crate::bootstrap::using_fixtures() {
            None
        } else {
            discover(backend).await?
        };
        Self::probe_selected(backend, local.as_ref()).await
    }

    pub async fn probe_selected(backend: Backend, local: Option<&LocalSolver>) -> Result<Self> {
        let path = worker_path(backend)?;
        let library = local.map(|local| local.library.clone());
        let probe = probe_library(backend, &path, library.as_deref(), false).await?;
        let worker_path = path.clone();
        let worker_hash = tokio::task::spawn_blocking(move || hash_file(&worker_path)).await??;
        Ok(Self {
            path,
            library,
            injections: None,
            display: None,
            manifest: BaselineManifest {
                name: probe.backend,
                version: probe.version,
                worker_hash,
                library_hash: probe.library_hash,
            },
        })
    }
}

pub(crate) fn worker_path(backend: Backend) -> Result<PathBuf> {
    let name = format!("rift-worker-{}", backend.name());
    let preferred = [
        std::env::var_os("RIFT_WORKER_DIR").map(PathBuf::from),
        std::env::current_exe()?.parent().map(Path::to_path_buf),
    ];
    find_executable(&name, preferred.into_iter().flatten())
        .with_context(|| format!("{name} is unavailable"))
}

async fn probe_library(
    backend: Backend,
    path: &Path,
    library: Option<&Path>,
    library_only: bool,
) -> Result<Probe> {
    let name = format!("rift-worker-{}", backend.name());
    let mut command = Command::new(path);
    if let Some(library) = library {
        command.env(dependencies::library_override(backend.name()), library);
    }
    if library_only {
        command.arg("--library-only");
    }
    command
        .arg("--probe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut process = ManagedProcess::spawn(command)?;
    let mut stdout = process
        .child
        .stdout
        .take()
        .context("worker probe stdout")?
        .take(16 * 1024);
    let mut stderr = process
        .child
        .stderr
        .take()
        .context("worker probe stderr")?
        .take(16 * 1024);
    let mut result = Vec::new();
    let mut errors = Vec::new();
    let (status, _, _) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::try_join!(
            process.wait(),
            async { Ok(stdout.read_to_end(&mut result).await?) },
            async { Ok(stderr.read_to_end(&mut errors).await?) },
        )
    })
    .await
    .context("worker probe timed out")??;
    ensure!(
        status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&errors).trim()
    );
    let probe: Probe = serde_json::from_slice(&result).context("invalid worker probe response")?;
    ensure!(
        probe.backend == backend.name(),
        "expected worker {name}, found {}",
        probe.backend
    );
    ensure!(
        probe.protocol_version == PROTOCOL_VERSION,
        "incompatible worker protocol"
    );
    let expected = dependencies::version(backend.name());
    ensure!(
        crate::bootstrap::using_fixtures() || probe.version == expected,
        "{name} reported {}, but RIFT requires {expected}",
        probe.version
    );
    if let Some(hash) = &probe.library_hash {
        blake3::Hash::from_hex(hash).context("invalid native solver library hash")?;
    }
    Ok(probe)
}

pub fn find_executable(
    name: &str,
    preferred: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    executable_candidates(name, preferred)
        .into_iter()
        .next()
        .map(|(_, resolved)| resolved)
}

pub fn executable_candidates(
    name: &str,
    preferred: impl IntoIterator<Item = PathBuf>,
) -> Vec<(PathBuf, PathBuf)> {
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    preferred
        .into_iter()
        .chain(std::env::split_paths(&search_path))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .filter_map(|path| {
            let metadata = path.metadata().ok()?;
            if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
                return None;
            }
            path.canonicalize().ok().map(|resolved| (path, resolved))
        })
        .collect()
}

fn hash_file(path: &Path) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    hash.update_reader(fs::File::open(path)?)?;
    Ok(hash.finalize().to_string())
}

pub async fn run(
    worker: Worker,
    paths: SessionPaths,
    budget: ResourceBudget,
    artifacts: Arc<ArtifactStore>,
    sink: EventSink,
    resources: Arc<Resources>,
    cancel: CancellationToken,
) {
    let exit = match drive(
        worker, &paths, budget, artifacts, &sink, &cancel, &resources,
    )
    .await
    {
        Ok(exit) => exit,
        Err(error) => {
            let detail = format!("{error:#}");
            eprintln!("baseline worker: {detail}");
            LaneExit {
                kind: LaneExitKind::Failed,
                native_status: None,
                detail: Some(detail),
            }
        }
    };
    let _ = sink
        .event(Event::LaneExited {
            lane: Lane::Baseline,
            exit,
        })
        .await;
}

async fn drive(
    worker: Worker,
    paths: &SessionPaths,
    budget: ResourceBudget,
    artifacts: Arc<ArtifactStore>,
    sink: &EventSink,
    cancel: &CancellationToken,
    resources: &Arc<Resources>,
) -> Result<LaneExit> {
    let remaining = sink.clock.remaining();
    let mut command = Command::new(worker.path);
    if let Some(library) = worker.library {
        command.env(
            dependencies::library_override(&worker.manifest.name),
            library,
        );
    }
    if let Some(hash) = &worker.manifest.library_hash {
        command.arg("--expected-library-hash").arg(hash);
    }
    command
        .arg("--model")
        .arg(paths.model())
        .arg("--time-limit")
        .arg(remaining.as_secs_f64().to_string())
        .arg("--threads")
        .arg(budget.baseline_threads.to_string())
        .arg("--event-channel")
        .arg("stdout")
        .current_dir(&paths.baseline)
        .env("RIFT_DATA_DIR", dependencies::data_dir()?)
        .env_remove("RIFT_MODEL_ID")
        .env_remove("RIFT_REPORT_SOCKET")
        .env_remove("RIFT_REPORT_MAILBOX")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for variable in [
        "OMP_NUM_THREADS",
        "OPENBLAS_NUM_THREADS",
        "MKL_NUM_THREADS",
        "NUMEXPR_NUM_THREADS",
    ] {
        command.env(variable, budget.baseline_threads.to_string());
    }
    if worker.injections.is_some() {
        command
            .arg("--solution-dir")
            .arg(artifacts.directory(ArtifactKind::Solution))
            .stdin(Stdio::piped());
    }
    let mut process = resources.spawn(command, Role::Baseline)?;
    let stdout = process
        .child
        .stdout
        .take()
        .context("baseline event channel")?;
    let mut stderr = process.child.stderr.take().context("baseline stderr")?;
    let mut stderr_log = tokio::fs::File::create(paths.baseline.join("stderr.log")).await?;
    let stderr_task =
        tokio::spawn(async move { tokio::io::copy(&mut stderr, &mut stderr_log).await });
    sink.event(Event::LaneStarted {
        lane: Lane::Baseline,
    })
    .await?;
    let exchange = async {
        let events = read_events(
            stdout,
            paths,
            &worker.manifest.version,
            &artifacts,
            sink,
            worker.display.as_deref(),
        );
        tokio::pin!(events);
        if let (Some(view), Some(input)) = (worker.injections, process.child.stdin.take()) {
            // Keep draining solver events even if the optional input pipe closes.
            tokio::select! {
                result = &mut events => return result,
                result = forward_solutions(view, input) => {
                    if let Err(error) = result && error.kind() != io::ErrorKind::BrokenPipe {
                        eprintln!("HiGHS solution injection stopped: {error}");
                    }
                }
            }
        }
        events.await
    };
    let read_result = tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        // A claim waiting for review may wake when admission closes, just
        // before cancellation reaches the worker. Use the same shutdown path.
        result = exchange => match result {
            Err(error) if error.is::<SessionFinalizing>() => None,
            other => Some(other),
        },
    };
    let (kind, native_status, detail) = match read_result {
        None => {
            process.terminate().await?;
            (LaneExitKind::Cancelled, None, None)
        }
        Some(Ok(status)) => {
            let waited = tokio::select! {
                status = process.wait() => status?,
                _ = cancel.cancelled() => process.terminate().await?,
            };
            if waited.success() && status.is_some() {
                (LaneExitKind::Completed, status, None)
            } else if cancel.is_cancelled() {
                (LaneExitKind::Cancelled, status, None)
            } else {
                (
                    LaneExitKind::Failed,
                    status,
                    Some(format!("worker exited with {waited}")),
                )
            }
        }
        Some(Err(error)) => {
            process.terminate().await?;
            (LaneExitKind::Failed, None, Some(format!("{error:#}")))
        }
    };
    stderr_task.await??;
    Ok(LaneExit {
        kind,
        native_status,
        detail,
    })
}

/// Only the Controller's verified, globally improving incumbent can cross
/// this pipe. A watch receiver coalesces updates if the worker falls behind.
async fn forward_solutions(
    mut view: watch::Receiver<SolveSnapshot>,
    mut input: impl tokio::io::AsyncWrite + Unpin,
) -> io::Result<()> {
    let mut best = f64::INFINITY;
    while view.changed().await.is_ok() {
        let id = {
            let snapshot = view.borrow_and_update();
            if snapshot.phase != SessionPhase::Running || snapshot.baseline.status.has_exited() {
                break;
            }
            let Some(primal) = snapshot.effective.primal else {
                continue;
            };
            let value = snapshot.objective_sense.normalize(primal.bound.value.get());
            if primal.bound.source != Lane::Adaptive
                || primal.bound.trust != TrustLevel::MiplibVerified
                || value >= best
            {
                continue;
            }
            best = value;
            primal.solution.artifact_id
        };
        input.write_all(format!("{id}\n").as_bytes()).await?;
    }
    Ok(())
}

async fn read_events(
    stdout: impl AsyncRead + Unpin,
    paths: &SessionPaths,
    version: &str,
    artifacts: &ArtifactStore,
    sink: &EventSink,
    display: Option<&crate::tui::History>,
) -> Result<Option<String>> {
    let mut stdout = BufReader::new(stdout);
    let mut log = tokio::fs::File::create(paths.baseline.join("stdout.log")).await?;
    let mut forwarded = tokio::fs::File::create(paths.input.join("baseline.log")).await?;
    let first = framing::read(&mut stdout).await?;
    ensure!(
        matches!(first, Some(WorkerMessage::Version { protocol_version: PROTOCOL_VERSION, version: ref actual }) if actual == version),
        "worker did not confirm the expected version and protocol"
    );
    let mut confirmations = VecDeque::new();
    let mut incumbent = None;
    let mut native_status = None;
    while let Some(message) = framing::read(&mut stdout).await? {
        ensure!(
            native_status.is_none(),
            "worker emitted an event after its final state"
        );
        match message {
            WorkerMessage::Version { .. } => bail!("duplicate worker version"),
            WorkerMessage::Log { text } => {
                log.write_all(text.as_bytes()).await?;
                forwarded.write_all(text.as_bytes()).await?;
            }
            WorkerMessage::Progress { nodes } => {
                if let Some(display) = display {
                    display.record_nodes(nodes);
                }
            }
            WorkerMessage::Incumbent { solution_bytes } => {
                if confirmations.len() == 2 {
                    finish_incumbent(&mut confirmations, &mut incumbent).await?;
                }
                let solution = artifacts
                    .receive(ArtifactKind::Solution, solution_bytes, &mut stdout)
                    .await?;
                let confirmation = sink
                    .claim(Lane::Baseline, Claim::PrimalSolution { solution })
                    .await?;
                confirmations.push_back(confirmation);
            }
            WorkerMessage::DualBound { value } => {
                sink.submit(Lane::Baseline, Claim::DualBound { value })
                    .await?;
            }
            WorkerMessage::Finished {
                status,
                native_status: report,
                bound,
            } => {
                sink.event(Event::BaselineStatusReported {
                    native_status: report.clone(),
                })
                .await?;
                if let Some(value) = bound {
                    sink.submit(Lane::Baseline, Claim::DualBound { value })
                        .await?;
                }
                while !confirmations.is_empty() {
                    finish_incumbent(&mut confirmations, &mut incumbent).await?;
                }
                let claim = match status {
                    WorkerStatus::Infeasible => Some(Claim::Infeasible),
                    WorkerStatus::Unbounded if incumbent.is_some() => Some(Claim::Unbounded),
                    WorkerStatus::Optimal => incumbent
                        .zip(bound)
                        .map(|(solution, bound)| Claim::Optimal { solution, bound }),
                    _ => None,
                };
                if let Some(claim) = claim {
                    sink.submit(Lane::Baseline, claim).await?;
                }
                native_status = Some(report);
            }
        }
    }
    log.flush().await?;
    forwarded.flush().await?;
    Ok(native_status)
}

async fn finish_incumbent(
    confirmations: &mut VecDeque<oneshot::Receiver<crate::runtime::ClaimReceipt>>,
    incumbent: &mut Option<ClaimId>,
) -> Result<()> {
    let confirmation = confirmations
        .pop_front()
        .ok_or_else(|| io::Error::other("no pending incumbent"))?;
    let receipt = confirmation
        .await
        .context("controller dropped baseline incumbent response")?;
    if receipt.disposition == ClaimDisposition::Accepted {
        *incumbent = Some(receipt.id);
    }
    Ok(())
}
