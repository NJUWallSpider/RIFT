//! Proof operations use the existing report transport. Only a Controller claim
//! can update bounds. Preparation and early Native jobs have no such authority.
use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    report,
    runtime::{
        Clock, EventSink,
        process::capture,
        resources::{Resources, Role},
    },
    session::PreparedModel,
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    bounds::ObjectiveSense,
    claim::{Claim, ClaimDisposition, FormalBound},
    event::Lane,
    protocol::{ProofCommand as Op, ReportOperation},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{net::UnixStream, process::Command, sync::Semaphore, task::JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub async fn client(header: &str, body: Option<PathBuf>) -> Result<()> {
    let command: Op = serde_json::from_str(header)?;
    let body = match body {
        Some(p) => Some(report::open(&p).await?),
        None => None,
    };
    let reply: Value =
        report::exchange(&report::request(ReportOperation::Proof { command })?, body).await?;
    println!("{reply}");
    Ok(())
}

pub struct Session {
    root: PathBuf,
    model: Arc<PreparedModel>,
    threads: u32,
    clock: Clock,
    cancel: CancellationToken,
    workers: Mutex<JoinSet<()>>,
    // Keep speculative builds separate from the existing formal verifier gate.
    builds: Semaphore,
    native: Semaphore,
    resources: Arc<Resources>,
    allowed: Vec<&'static str>,
}

impl Session {
    pub fn new(
        root: PathBuf,
        model: Arc<PreparedModel>,
        threads: u32,
        clock: Clock,
        cancel: CancellationToken,
        resources: Arc<Resources>,
        allowed: Vec<&'static str>,
    ) -> Result<Arc<Self>> {
        for d in ["receipts", "targets"] {
            fs::create_dir_all(root.join(d))?;
        }
        let session = Arc::new(Self {
            root,
            model,
            threads,
            clock,
            cancel,
            resources,
            allowed,
            workers: Default::default(),
            builds: Semaphore::new(1),
            native: Semaphore::new(1),
        });
        if threads > 1 && super::profile::load().is_some() {
            let task = session.clone();
            session.spawn(async move {
                let _ = task.stage("input", None, None, None).await;
            })?;
        }
        Ok(session)
    }

    pub fn configure(&self, cmd: &mut Command) {
        self.resources.place(cmd, Role::Adaptive);
        cmd.env("RIFT_PROOF_CACHE", &self.root)
            .env("RIFT_PROOF_THREADS", self.threads.to_string())
            .env("RIFT_BROKER_ALLOWED", self.allowed.join(","))
            .env_remove("RIFT_PROOF_CLIENT");
    }

    pub(super) async fn formal_permit(&self) -> Result<Option<tokio::sync::SemaphorePermit<'_>>> {
        Ok(if self.threads == 1 {
            Some(self.builds.acquire().await?)
        } else {
            None
        })
    }

    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) -> Result<()> {
        let mut workers = self.workers.lock().unwrap();
        ensure!(
            !self.cancel.is_cancelled() && !self.clock.expired(),
            "solve ended"
        );
        while workers.try_join_next().is_some() {}
        workers.spawn(task);
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.cancel.cancel();
        let mut workers = std::mem::take(&mut *self.workers.lock().unwrap());
        while workers.join_next().await.is_some() {}
    }

    fn sense(&self) -> &'static str {
        match self.model.sense {
            ObjectiveSense::Minimize => "min",
            ObjectiveSense::Maximize => "max",
        }
    }

    async fn stage(
        &self,
        stage: &str,
        file: Option<&PathBuf>,
        kind: Option<&str>,
        value: Option<&str>,
    ) -> Result<Value> {
        let gate = if stage == "native" && self.threads > 1 {
            &self.native
        } else {
            &self.builds
        };
        let _permit = tokio::select! {
            permit = gate.acquire() => permit?,
            _ = self.cancel.cancelled() => anyhow::bail!("session ended"),
        };
        let dir = tempfile::tempdir()?;
        let mut cmd = super::command(dir.path())?;
        self.configure(&mut cmd);
        cmd.env("RIFT_PROOF_THREADS", "1")
            .env("RIFT_HOST_STAGE", stage)
            .arg("verify")
            .arg(file.map_or_else(|| self.model.checker.model_path(), |p| p.as_path()))
            .arg("--model")
            .arg(self.model.checker.model_path())
            .args(["--sense", self.sense()]);
        if let Some(k) = kind {
            cmd.args(["--kind", k]);
        }
        if let Some(v) = value {
            cmd.arg(format!("--value={v}"));
        }
        let (status, out, err) = tokio::select! {
            result = capture(cmd,self.clock.remaining()) => result?,
            _ = self.cancel.cancelled() => anyhow::bail!("session ended"),
        };
        ensure!(status.success(), "{}", err.trim());
        Ok(serde_json::from_str(&out)?)
    }

    fn receipt(&self, id: Uuid, status: &str, data: Value) -> Result<Value> {
        let receipt = json!({"id":id,"status":status,"result":data});
        let dir = self.root.join("receipts");
        let tmp = dir.join(format!("{id}.tmp"));
        fs::write(&tmp, serde_json::to_vec(&receipt)?)?;
        fs::rename(tmp, dir.join(id.to_string()))?;
        Ok(receipt)
    }

    pub async fn handle(
        self: &Arc<Self>,
        op: Op,
        socket: &mut UnixStream,
        artifacts: &ArtifactStore,
        sink: EventSink,
    ) -> Result<Value> {
        let bytes = match &op {
            Op::Status { id } => {
                let file = self
                    .root
                    .join("receipts")
                    .join(Uuid::parse_str(id)?.to_string());
                return Ok(serde_json::from_slice(
                    &fs::read(file).context("unknown proof task")?,
                )?);
            }
            Op::Native { bytes } => {
                ensure!(
                    matches!(crate::broker::mode().as_str(), "native" | "solver"),
                    "native disabled"
                );
                *bytes
            }
            Op::Prepare { bytes, sense, .. } | Op::Verify { bytes, sense, .. } => {
                ensure!(
                    sense.as_deref().is_none_or(|s| s == self.sense()),
                    "wrong objective sense"
                );
                *bytes
            }
        };
        ensure!(bytes > 0 && bytes <= 64 << 20, "invalid proof size");
        let id = artifacts
            .receive(ArtifactKind::Evidence, bytes, socket)
            .await?;
        let file = artifacts.path(ArtifactKind::Evidence, id);
        let task = self.clone();
        let token = Uuid::new_v4();
        match op {
            Op::Prepare { kind, value, .. } => {
                let prepared = self
                    .stage("prepare", Some(&file), Some(&kind), value.as_deref())
                    .await?;
                if self.threads > 1 && prepared["target_hit"] != true {
                    self.spawn(async move {
                        let _ = task
                            .stage("warm", Some(&file), Some(&kind), value.as_deref())
                            .await;
                    })?;
                }
                Ok(prepared)
            }
            Op::Native { .. } => {
                let pending = self.receipt(token, "pending", Value::Null)?;
                self.spawn(async move {
                    match task.stage("native", Some(&file), None, None).await {
                        Ok(v) => {
                            let _ = task.receipt(token, "completed", v);
                        }
                        Err(e) => {
                            let _ = task.receipt(token, "failed", json!(e.to_string()));
                        }
                    }
                })?;
                Ok(pending)
            }
            Op::Verify {
                kind, value, wait, ..
            } => {
                let evidence = Some(id);
                let claim = match kind.as_str() {
                    "infeasible" if value.is_none() => Claim::Infeasible { evidence },
                    "unbounded" if value.is_none() => Claim::Unbounded { evidence },
                    "optimal" | "bound" => {
                        let decimal = value.context("missing bound")?;
                        Claim::DualBound {
                            value: decimal.parse::<f64>()?.try_into()?,
                            formal: Some(FormalBound {
                                decimal,
                                optimal: kind == "optimal",
                            }),
                            evidence,
                        }
                    }
                    _ => anyhow::bail!("invalid proof goal"),
                };
                let receiver = sink.claim(Lane::Adaptive, claim).await?;
                let pending = self.receipt(token, "pending", Value::Null)?;
                let finish = async move {
                    let r = tokio::select! {
                        biased;
                        result=receiver=>result?,
                        _=task.cancel.cancelled()=>return task.receipt(token,"failed",json!("session ended")),
                    };
                    let status = if r.disposition == ClaimDisposition::Accepted {
                        "accepted"
                    } else {
                        "rejected"
                    };
                    let detail = r
                        .detail
                        .map(|s| serde_json::from_str(&s).unwrap_or(Value::String(s)));
                    task.receipt(
                        token,
                        status,
                        json!({"claim_id":r.id,"trust":r.trust,"detail":detail}),
                    )
                };
                if wait {
                    return finish.await;
                }
                self.spawn(async move {
                    let _ = finish.await;
                })?;
                Ok(pending)
            }
            Op::Status { .. } => unreachable!(),
        }
    }
}
