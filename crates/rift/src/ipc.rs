use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    framing,
    runtime::EventSink,
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    ArtifactId, ModelId,
    claim::{Claim, ClaimDisposition},
    event::{Event, Lane},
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
pub(crate) const CONNECTION_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const CONNECTION_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Admissions {
    closed: bool,
    replies:
        std::collections::HashMap<String, (ArtifactId, watch::Receiver<Option<ReportResponse>>)>,
}
#[derive(Clone)]
struct Channel {
    model: ModelId,
    artifacts: Arc<ArtifactStore>,
    sink: EventSink,
    snapshots: watch::Receiver<SolveSnapshot>,
    admissions: Arc<tokio::sync::Mutex<Admissions>>,
    finished: CancellationToken,
    broker: Option<Arc<crate::broker::Broker>>,
}

pub struct ReportSocket {
    pub finished: CancellationToken,
    pub broker: Option<Arc<crate::broker::Broker>>,
    pub(crate) listener: UnixListener,
    path: PathBuf,
    _directory: TempDir,
}

impl ReportSocket {
    pub fn bind() -> Result<Self> {
        let directory = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .prefix("rift-")
            .tempdir_in("/tmp")?;
        let path = directory.path().canonicalize()?.join("report.sock");
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            finished: CancellationToken::new(),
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
        let channel = Channel {
            model,
            artifacts,
            sink,
            snapshots,
            admissions: Default::default(),
            finished: self.finished.clone(),
            broker: self.broker.clone(),
        };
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
                        let channel = channel.clone();
                        connections.spawn(async move {
                            let result = tokio::time::timeout(
                                CONNECTION_TIMEOUT,
                                handle(socket, channel),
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

async fn handle(mut socket: UnixStream, channel: Channel) -> Result<()> {
    let Channel {
        model,
        artifacts,
        sink,
        snapshots,
        admissions,
        finished,
        broker,
    } = channel;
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
    if let ReportOperation::Broker { command } = request.operation {
        let result = if let Some(broker) = broker {
            let body = crate::broker::Broker::receive(&command, &mut socket).await?;
            let admission = admissions.lock().await;
            if admission.closed {
                Err(anyhow::anyhow!("channel closed"))
            } else {
                broker.handle(false, command, body).await
            }
        } else {
            Err(anyhow::anyhow!("managed solver unavailable"))
        };
        return Ok(framing::write(&mut socket,&result.unwrap_or_else(|_|serde_json::json!({"error":"managed solver unavailable or unsupported request"}))).await?);
    }
    if matches!(request.operation, ReportOperation::Status) {
        let status = snapshots.borrow().adaptive_status();
        return Ok(framing::write(&mut socket, &status).await?);
    }
    let finish = matches!(request.operation, ReportOperation::Finish);
    let event = match request.operation {
        ReportOperation::Finish => Event::AdaptiveFinished {
            request_id: request.request_id.clone(),
        },
        ReportOperation::Method { evidence_bytes } => Event::MethodReceived {
            artifact: receive_evidence(&artifacts, evidence_bytes, &mut socket).await?,
        },
        ReportOperation::DualBound {
            value,
            evidence_bytes,
        } => {
            ensure!(
                rift_core::exact::decimal(&value)
                    .and_then(|q| rift_core::exact::display(&q))
                    .is_some(),
                "invalid decimal"
            );
            Event::BoundReported {
                value,
                evidence: receive_evidence(&artifacts, evidence_bytes, &mut socket).await?,
            }
        }
        operation => Event::ClaimReceived {
            lane: Lane::Adaptive,
            claim: read_claim(operation, &artifacts, &mut socket).await?,
        },
    };
    let mut guard = admissions.lock().await;
    let fingerprint = ArtifactId::of(&serde_json::to_vec(&event)?);
    if let Some((previous, mut prior)) = guard.replies.get(&request.request_id).cloned() {
        drop(guard);
        ensure!(
            previous == fingerprint,
            "request ID reused for a different report"
        );
        let response = prior.wait_for(Option::is_some).await?.clone().unwrap();
        return Ok(framing::write(&mut socket, &response).await?);
    }
    let (tx, rx) = watch::channel(None);
    let pending = if guard.closed {
        Err(anyhow::anyhow!("adaptive channel closed"))
    } else {
        sink.request(event).await
    };
    if pending.is_ok() && finish {
        guard.closed = true
    }
    guard
        .replies
        .insert(request.request_id.clone(), (fingerprint, rx));
    drop(guard);
    let processed = async { Ok::<_, anyhow::Error>(pending?.await?) }.await;
    let mut response = ReportResponse {
        request_id: request.request_id,
        claim_id: None,
        accepted: false,
        trust: None,
        effective_dual_bound: snapshots
            .borrow()
            .adaptive_status()
            .effective
            .dual
            .map(|bound| bound.value),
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
    tx.send_replace(Some(response.clone()));
    let sent = framing::write(&mut socket, &response).await;
    if finish && response.accepted {
        finished.cancel();
    }
    sent?;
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
        ReportOperation::Infeasible { evidence_bytes } => Claim::Infeasible {
            evidence: Some(receive_evidence(artifacts, evidence_bytes, socket).await?),
        },
        ReportOperation::Unbounded { evidence_bytes } => Claim::Unbounded {
            evidence: Some(receive_evidence(artifacts, evidence_bytes, socket).await?),
        },
        ReportOperation::Retract { claim_id } => Claim::Retract { claim_id },
        _ => bail!("operation unavailable on this channel"),
    })
}

async fn receive_evidence(
    artifacts: &ArtifactStore,
    bytes: u64,
    socket: &mut UnixStream,
) -> Result<ArtifactId> {
    ensure!(bytes > 0, "evidence file is empty");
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
