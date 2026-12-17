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
    claim::{Claim, ClaimDisposition},
    controller::{AdaptiveFeedback, FeedbackKind, ProofKind, ProofTarget},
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
    target: Mutex<Option<ProofTarget>>,
    instance: tokio::sync::OnceCell<Result<(), String>>,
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
            target: Default::default(),
            instance: Default::default(),
            builds: Semaphore::new(1),
            native: Semaphore::new(1),
        });
        if super::profile::load().is_some() {
            let task = session.clone();
            session.spawn(async move {
                let _ = task.instance().await;
            })?;
        }
        Ok(session)
    }

    pub async fn instance(&self) -> Result<()> {
        if super::profile::load().is_none() {
            return Ok(());
        }
        self.instance
            .get_or_init(|| async {
                self.stage("input", None, None, None)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            })
            .await
            .clone()
            .map_err(anyhow::Error::msg)
    }

    pub fn dispatch(
        self: &Arc<Self>,
        target: Option<ProofTarget>,
        feedback: tokio::sync::watch::Sender<Option<AdaptiveFeedback>>,
        snapshot: &rift_core::state::SolveSnapshot,
    ) -> Result<()> {
        let mut active = self.target.lock().unwrap();
        *active = target.clone();
        let root = self.root.join("targets");
        let current = root.join("current");
        if current.is_symlink() {
            fs::remove_file(&current)?;
        }
        let mut note = AdaptiveFeedback {
            kind: FeedbackKind::ProofGoalInvalidated,
            detail: "The previous proof goal is no longer active.".into(),
            related_claims: vec![],
            revoked_claims: vec![],
            current_primal: snapshot.effective.primal.map(|p| p.bound.value),
            current_dual: snapshot.effective.dual.map(|d| d.value),
        };
        let Some(target) = target else {
            feedback.send_replace(Some(note));
            return Ok(());
        };
        let task = self.clone();
        self.spawn(async move {
            let (kind, value) = statement(&target);
            let prepared = task.publish_goal(&target).await;
            {
                let active = task.target.lock().unwrap();
                if active.as_ref() != Some(&target) {
                    return;
                }
                note.kind = FeedbackKind::ProofGoalIssued;
                note.related_claims.push(target.trigger);
                note.detail = match &prepared {
                    Ok(()) => format!(
                        "Goal {} ready. {kind} {} ({}). Read $RIFT_GOAL. Prove theorem solution : Goal and submit with rift proof verify myproof.",
                        target.id.0, value.unwrap_or(""), task.sense()
                    ),
                    Err(e) => format!("Goal {} could not be built. {e}", target.id.0),
                };
                feedback.send_replace(Some(note));
            }
            if prepared.is_ok() && task.threads > 1 {
                let _ = task.stage("warm", None, Some(kind), value).await;
            }
        })
    }

    async fn publish_goal(&self, target: &ProofTarget) -> Result<()> {
        self.instance().await?;
        let (kind, value) = statement(target);
        let result = self.stage("goal", None, Some(kind), value).await?;
        let base = result["base"].as_str().context("missing prepared goal")?;
        let root = self.root.join("targets");
        let link = format!("issued-{}", target.id.0);
        let active = self.target.lock().unwrap();
        ensure!(active.as_ref() == Some(target), "superseded target");
        std::os::unix::fs::symlink(base, root.join(&link))?;
        std::os::unix::fs::symlink(link, root.join("current"))?;
        Ok(())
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
            Op::Draft { bytes, target } | Op::Verify { bytes, target, .. } => {
                ensure!(
                    self.target
                        .lock()
                        .unwrap()
                        .as_ref()
                        .is_some_and(|t| t.id == *target),
                    "no matching active proof goal"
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
            Op::Draft { target, .. } => {
                let goal = self
                    .target
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|t| t.id == target)
                    .context("inactive proof goal")?;
                let (kind, value) = statement(&goal);
                let prepared = self.stage("draft", Some(&file), Some(kind), value).await?;
                if self.threads > 1 && prepared["target_hit"] != true {
                    self.spawn(async move {
                        let (kind, value) = statement(&goal);
                        let _ = task.stage("warm", Some(&file), Some(kind), value).await;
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
            Op::Verify { target, wait, .. } => {
                let claim = Claim::Proof {
                    target,
                    evidence: id,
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

fn statement(goal: &ProofTarget) -> (&'static str, Option<&str>) {
    match &goal.kind {
        ProofKind::Bound(f) => ("bound", Some(&f.decimal)),
        ProofKind::Infeasible => ("infeasible", None),
        ProofKind::Unbounded => ("unbounded", None),
    }
}
