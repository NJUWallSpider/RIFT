use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    framing,
    runtime::EventSink,
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    ModelId,
    claim::{Claim, ClaimDisposition},
    event::{BindingStatus, Event, Lane, ModelBinding},
    protocol::{
        MAX_MODEL_SOURCE, PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse,
    },
    state::SolveSnapshot,
};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    net::{UnixListener, UnixStream},
    sync::{mpsc, watch},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

const MAX_CONNECTIONS: usize = 8;
pub(crate) const CONNECTION_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const CONNECTION_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Clone)]
struct SubmissionQueue {
    next: Arc<AtomicU64>,
    proof: Arc<tokio::sync::Mutex<()>>,
    sender: mpsc::Sender<ModelBinding>,
    solves: Option<mpsc::Sender<crate::proof::solver::Job>>,
}

pub struct ReportSocket {
    bindings: SubmissionQueue,
    listener: UnixListener,
    path: PathBuf,
    _directory: TempDir,
}

impl ReportSocket {
    pub fn bind() -> Result<(Self, mpsc::Receiver<ModelBinding>)> {
        let directory = tempfile::Builder::new()
            .prefix("rift-")
            .tempdir_in("/tmp")?;
        let path = directory.path().canonicalize()?.join("report.sock");
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let (sender, receiver) = mpsc::channel(4);
        Ok((
            Self {
                bindings: SubmissionQueue {
                    next: Arc::new(AtomicU64::new(1)),
                    proof: Default::default(),
                    sender,
                    solves: None,
                },
                listener,
                path,
                _directory: directory,
            },
            receiver,
        ))
    }

    pub(crate) fn enable_solves(&mut self) -> mpsc::Receiver<crate::proof::solver::Job> {
        let (tx, rx) = mpsc::channel(MAX_CONNECTIONS);
        self.bindings.solves = Some(tx);
        rx
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn serve(
        self,
        model: ModelId,
        artifacts: Arc<ArtifactStore>,
        sink: EventSink,
        snapshots: watch::Receiver<SolveSnapshot>,
        cancel: CancellationToken,
    ) {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = connections.join_next(), if !connections.is_empty() => {}
                accepted = self.listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                    let socket = match accepted {
                        Ok((socket, _)) => socket,
                        Err(error) => {
                            eprintln!("accept {}: {error}", self.path().display());
                            break;
                        }
                    };
                    let can_connect = socket.peer_cred().is_ok_and(|cred| {
                        cred.uid() == rustix::process::geteuid().as_raw()
                    });
                    if can_connect {
                        let artifacts = Arc::clone(&artifacts);
                        let sink = sink.clone();
                        let snapshots = snapshots.clone();
                        let bindings = self.bindings.clone();
                        connections.spawn(async move {
                            let result = tokio::time::timeout(
                                CONNECTION_TIMEOUT,
                                handle(socket, model, artifacts, sink, snapshots, bindings),
                            ).await;
                            if let Ok(Err(error)) = result {
                                eprintln!("report socket: {error:#}");
                            }
                        });
                    }
                }
            }
        }
        let drain = async { while connections.join_next().await.is_some() {} };
        if tokio::time::timeout(CONNECTION_DRAIN_TIMEOUT, drain)
            .await
            .is_err()
        {
            connections.shutdown().await;
        }
    }
}

async fn handle(
    mut socket: UnixStream,
    model: ModelId,
    artifacts: Arc<ArtifactStore>,
    sink: EventSink,
    snapshots: watch::Receiver<SolveSnapshot>,
    bindings: SubmissionQueue,
) -> Result<()> {
    let Some(request) = framing::read::<ReportRequest>(&mut socket).await? else {
        return Ok(());
    };
    ensure!(
        !request.request_id.is_empty() && request.request_id.len() <= 128,
        "invalid request ID"
    );
    if request.model_id != model || request.protocol_version != PROTOCOL_VERSION {
        bail!("report model ID or protocol version does not match this session");
    }
    if matches!(request.operation, ReportOperation::Status) {
        let status = snapshots.borrow().adaptive_status();
        return Ok(framing::write(&mut socket, &status).await?);
    }
    let mut response = ReportResponse {
        request_id: request.request_id,
        claim_id: None,
        binding_revision: None,
        accepted: false,
        trust: None,
        effective_dual_bound: snapshots.borrow().effective.dual.map(|bound| bound.value),
        detail: None,
        verification_error: None,
    };
    if snapshots.borrow().no_verify
        && matches!(
            request.operation,
            ReportOperation::ModelBind { .. }
                | ReportOperation::ProofFinish { .. }
                | ReportOperation::SolveModel { .. }
        )
    {
        response.detail = Some("Lean operations are disabled in --no-verify mode".into());
        return Ok(framing::write(&mut socket, &response).await?);
    }
    if let ReportOperation::SolveModel {
        backend,
        options,
        model: term,
        archive_bytes,
    } = request.operation
    {
        let queued = async {
            ensure!(
                (1..=rift_core::protocol::MAX_PROOF_BYTES).contains(&archive_bytes)
                    && term.is_object(),
                "invalid solver input size"
            );
            let input = artifacts
                .receive(ArtifactKind::SolverInput, archive_bytes, &mut socket)
                .await?;
            let id = uuid::Uuid::new_v4().simple().to_string();
            let job = crate::proof::solver::Job {
                id: id.clone(),
                backend,
                options,
                term,
                snapshot: artifacts.path(ArtifactKind::SolverInput, input),
            };
            bindings
                .solves
                .context("solver service disabled")?
                .try_send(job)
                .map_err(|_| anyhow::anyhow!("solver queue full or stopped"))?;
            Ok::<_, anyhow::Error>(id)
        }
        .await;
        response.accepted = queued.is_ok();
        response.detail = Some(queued.unwrap_or_else(|err| format!("{err:#}")));
        return Ok(framing::write(&mut socket, &response).await?);
    }
    if let ReportOperation::ProofFinish {
        goal_id,
        binding_revision,
        archive_bytes,
    } = request.operation
    {
        let queued = async {
            ensure!((1..=rift_core::protocol::MAX_PROOF_BYTES).contains(&archive_bytes), "invalid proof size");
            let snapshot = artifacts.receive(ArtifactKind::Proof, archive_bytes, &mut socket).await?;
            let _submission = bindings.proof.try_lock().context("replay_busy")?;
            let mut view = snapshots.clone();
            let attempts = {
                let before = view.borrow();
                ensure!(before.proof.id().is_some(), "no_active_goal");
                ensure!(before.proof.id() == Some(goal_id), "stale_goal");
                ensure!(before.proof.accepts(), "replay_busy");
                let bound = ModelBinding::for_proof(before.binding.as_ref()).map_err(anyhow::Error::msg)?;
                ensure!(bound.revision == binding_revision, "stale_binding: check rift status --json");
                before.proof.attempts
            };
            sink.event(Event::ProofSubmitted { goal_id, binding_revision, snapshot }).await?;
            let current = view.wait_for(|s| {
                s.proof.attempts > attempts || s.proof.id() != Some(goal_id)
                    || s.binding.as_ref().map(|b| b.revision) != Some(binding_revision)
                    || s.phase != rift_core::state::SessionPhase::Running
            }).await?;
            ensure!(current.binding.as_ref().map(|b| b.revision) == Some(binding_revision),
                "stale_binding: check rift status --json");
            ensure!(
                current.proof.id() == Some(goal_id) && current.proof.attempts > attempts
                    && current.proof.snapshot == Some(snapshot),
                "stale_goal"
            );
            Ok::<_, anyhow::Error>(format!(
                "Received snapshot {snapshot} for goal {goal_id}. Check rift status --json for the Replay verdict."
            ))
        }.await;
        response.accepted = queued.is_ok();
        response.detail = Some(queued.unwrap_or_else(|err| format!("{err:#}")));
        return Ok(framing::write(&mut socket, &response).await?);
    }
    if let ReportOperation::ModelBind {
        module,
        declaration,
        source_bytes,
    } = request.operation
    {
        let queued = async {
            ensure!(
                (1..=MAX_MODEL_SOURCE).contains(&source_bytes),
                "invalid model snapshot size"
            );
            ensure!(
                crate::report::valid_name(&module) && crate::report::valid_name(&declaration),
                "invalid Lean module or declaration"
            );
            let snapshot = artifacts
                .receive(ArtifactKind::ModelSource, source_bytes, &mut socket)
                .await?;
            ensure!(
                !crate::design::fixed_base(),
                "the fixed base is host-bound and cannot be replaced"
            );
            let permit = bindings
                .sender
                .try_reserve()
                .context("binding queue full or stopped")?;
            let revision = bindings.next.fetch_add(1, Ordering::Relaxed);
            let binding = ModelBinding {
                revision,
                module,
                declaration,
                snapshot,
                base_model_hash: None,
                status: BindingStatus::Checking,
                detail: "queued for exact comparison".into(),
            };
            sink.event(Event::BindingUpdated {
                binding: binding.clone(),
            })
            .await?;
            permit.send(binding);
            Ok::<_, anyhow::Error>(revision)
        }
        .await;
        match queued {
            Ok(revision) => {
                response.binding_revision = Some(revision);
                response.accepted = true;
                response.detail =
                    Some("queued for exact comparison; poll rift status --json".into());
            }
            Err(error) => response.detail = Some(format!("{error:#}")),
        }
        return Ok(framing::write(&mut socket, &response).await?);
    }
    let processed = async {
        let claim = read_claim(request.operation, &artifacts, &mut socket).await?;
        let receipt = sink.claim(Lane::Adaptive, claim).await?.await?;
        Ok::<_, anyhow::Error>(receipt)
    }
    .await;
    response.effective_dual_bound = snapshots.borrow().effective.dual.map(|bound| bound.value);
    match processed {
        Ok(receipt) => {
            response.claim_id = Some(receipt.id);
            response.trust = Some(receipt.trust);
            response.accepted = receipt.disposition == ClaimDisposition::Accepted;
            response.detail = receipt.detail;
            response.verification_error = receipt.verification_error;
        }
        Err(error) => response.detail = Some(format!("{error:#}")),
    }
    framing::write(&mut socket, &response).await?;
    Ok(())
}

async fn read_claim(
    operation: ReportOperation,
    artifacts: &ArtifactStore,
    socket: &mut UnixStream,
) -> Result<Claim> {
    Ok(match operation {
        ReportOperation::PrimalSolution { solution_bytes } => {
            ensure!(solution_bytes > 0, "solution file is empty");
            Claim::PrimalSolution {
                solution: artifacts
                    .receive(ArtifactKind::Solution, solution_bytes, socket)
                    .await?,
            }
        }
        ReportOperation::DualBound { value } => Claim::DualBound { value },
        ReportOperation::Infeasible => Claim::Infeasible,
        ReportOperation::Unbounded => Claim::Unbounded,
        ReportOperation::Retract { claim_id } => Claim::Retract { claim_id },
        ReportOperation::Status
        | ReportOperation::ProofFinish { .. }
        | ReportOperation::SolveModel { .. }
        | ReportOperation::ModelBind { .. } => unreachable!(),
    })
}

pub async fn connect() -> Result<UnixStream> {
    let path = std::env::var_os("RIFT_REPORT_SOCKET").context("no active RIFT report socket")?;
    UnixStream::connect(path)
        .await
        .context("connect to controller")
}
