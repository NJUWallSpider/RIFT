use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    framing,
    runtime::EventSink,
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    ArtifactId, ModelId,
    claim::{Claim, ClaimDisposition},
    event::Lane,
    protocol::{PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse},
    state::SolveSnapshot,
};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    net::{UnixListener, UnixStream},
    sync::watch,
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

const MAX_CONNECTIONS: usize = 8;
pub(crate) const CONNECTION_TIMEOUT: Duration = Duration::from_secs(3600);
pub(crate) const CONNECTION_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

pub struct ReportSocket {
    pub proof: Option<Arc<crate::proof::session::Session>>,
    pub broker: Option<Arc<crate::broker::Broker>>,
    listener: UnixListener,
    path: PathBuf,
    _directory: TempDir,
}

impl ReportSocket {
    pub fn bind() -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("rift-")
            .tempdir_in("/tmp")?;
        let path = directory.path().canonicalize()?.join("report.sock");
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            proof: None,
            broker: None,
            listener,
            path,
            _directory: directory,
        })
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
                        let broker = self.broker.clone();
                        let proof = self.proof.clone();
                        let sink = sink.clone();
                        let snapshots = snapshots.clone();
                        connections.spawn(async move {
                            let result = tokio::time::timeout(
                                CONNECTION_TIMEOUT,
                                handle(socket, model, artifacts, sink, snapshots, broker, proof),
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
    broker: Option<Arc<crate::broker::Broker>>,
    proof: Option<Arc<crate::proof::session::Session>>,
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
    if let ReportOperation::Proof { command } = request.operation {
        let response = async {
            proof
                .context("proof session unavailable")?
                .handle(command, &mut socket, &artifacts, sink)
                .await
        }
        .await
        .unwrap_or_else(|e| serde_json::json!({"error":format!("{e:#}")}));
        return Ok(framing::write(&mut socket, &response).await?);
    }
    if let ReportOperation::Broker { command } = request.operation {
        let response = async {
            broker
                .context("solver broker disabled")?
                .handle(command, &mut socket)
                .await
        }
        .await
        .unwrap_or_else(|e| serde_json::json!({"error":format!("{e:#}")}));
        return Ok(framing::write(&mut socket, &response).await?);
    }
    if matches!(request.operation, ReportOperation::Status) {
        let status = snapshots.borrow().adaptive_status();
        return Ok(framing::write(&mut socket, &status).await?);
    }
    let processed = async {
        let claim = read_claim(request.operation, &artifacts, &mut socket).await?;
        let receipt = sink.claim(Lane::Adaptive, claim).await?.await?;
        Ok::<_, anyhow::Error>(receipt)
    }
    .await;
    let mut response = ReportResponse {
        request_id: request.request_id,
        claim_id: None,
        accepted: false,
        trust: None,
        effective_dual_bound: snapshots.borrow().effective.dual.map(|bound| bound.value),
        detail: None,
        verification_error: None,
    };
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
        ReportOperation::DualBound {
            formal,
            evidence_bytes,
        } => Claim::DualBound {
            value: formal.decimal.parse::<f64>()?.try_into()?,
            formal: Some(formal),
            evidence: Some(receive_evidence(artifacts, evidence_bytes, socket).await?),
        },
        ReportOperation::Infeasible { evidence_bytes } => Claim::Infeasible {
            evidence: Some(receive_evidence(artifacts, evidence_bytes, socket).await?),
        },
        ReportOperation::Unbounded { evidence_bytes } => Claim::Unbounded {
            evidence: Some(receive_evidence(artifacts, evidence_bytes, socket).await?),
        },
        ReportOperation::Retract { claim_id } => Claim::Retract { claim_id },
        ReportOperation::Status
        | ReportOperation::Broker { .. }
        | ReportOperation::Proof { .. } => unreachable!(),
    })
}

async fn receive_evidence(
    artifacts: &ArtifactStore,
    bytes: u64,
    socket: &mut UnixStream,
) -> Result<ArtifactId> {
    ensure!(bytes > 0, "evidence file is empty");
    ensure!(bytes <= 64 * 1024 * 1024, "proof exceeds 64 MiB");
    artifacts
        .receive(ArtifactKind::Evidence, bytes, socket)
        .await
}

pub async fn connect() -> Result<UnixStream> {
    let path = std::env::var_os("RIFT_REPORT_SOCKET").context("no active RIFT report socket")?;
    UnixStream::connect(path)
        .await
        .context("connect to controller")
}
