use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    broker::Broker,
    framing,
    ipc::ReportSocket,
    report,
    runtime::EventSink,
    session::SessionPaths,
    verification::{Engine, Job, Mode, WarmCase, snapshot},
};
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use rift_core::{
    ArtifactId, ClaimId,
    claim::ClaimDisposition,
    event::Event,
    proof::Attempt,
    protocol::{
        ManagedOperation, PROTOCOL_VERSION, ProofCommand as Op, ReportOperation, ReportRequest,
    },
    state::SolveSnapshot,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt},
    net::UnixStream,
    sync::{Mutex, mpsc, watch},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(name = "rift-proof")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    Status {
        #[arg(long)]
        json: bool,
    },
    Events {
        #[arg(long, default_value_t = 0)]
        after: u64,
        #[arg(long)]
        wait: bool,
    },
    /// Private transport for the authoring copy of VERIFT.
    #[command(hide = true)]
    Managed {
        #[arg(value_parser = parse_operation)]
        operation: ManagedOperation,
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        proof: Option<PathBuf>,
        #[arg(long)]
        scope: String,
    },
    /// Submit the exported claim directly or target a specific Controller goal.
    Submit {
        #[arg(long)]
        goal: Option<String>,
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        proof: PathBuf,
    },
    Refute {
        #[arg(long)]
        claim: String,
        #[arg(long)]
        solution: PathBuf,
    },
    Result {
        #[arg(long)]
        attempt: String,
    },
    Broker {
        #[command(subcommand)]
        command: crate::broker::Action,
    },
}
fn parse_operation(s: &str) -> Result<ManagedOperation, String> {
    match s {
        "warmup" => Ok(ManagedOperation::Warmup),
        "prefetch" => Ok(ManagedOperation::Prefetch),
        "check-lean" => Ok(ManagedOperation::CheckLean),
        "verify" => Ok(ManagedOperation::Verify),
        _ => Err("unsupported VERIFT operation".into()),
    }
}

pub async fn client() -> Result<()> {
    let (command, body) = match Cli::parse().command {
        Action::Broker { command } => return crate::broker::client(command).await,
        Action::Status { .. } => (Op::Status, None),
        Action::Events { after, wait } => (Op::Events { after, wait }, None),
        Action::Result { attempt } => (Op::Result { attempt }, None),
        Action::Refute { claim, solution } => {
            let (file, bytes) = report::open(&solution).await?;
            (
                Op::Refute {
                    claim: ClaimId(claim.trim_start_matches('C').parse()?),
                    bytes,
                },
                Some((file, bytes)),
            )
        }
        Action::Managed {
            operation,
            case,
            proof,
            scope,
        } => {
            if operation == ManagedOperation::Warmup {
                // The SDK still has the prepared job here. This hint is local
                // to the author and independent of host warmup admission.
                let _ = crate::verification::select_scratch_profile(&case);
            }
            ensure!(
                proof.is_none()
                    == matches!(
                        operation,
                        ManagedOperation::Prefetch | ManagedOperation::Warmup
                    ),
                "invalid proof input for operation"
            );
            let (file, bytes, digest) = snapshot::pack_inputs(&case, proof.as_deref())?;
            let command = Op::Managed {
                bytes,
                digest,
                operation,
                scope: serde_json::from_str(&scope)?,
            };
            let request = report::request(ReportOperation::Proof { command })?;
            let reply: Value =
                report::exchange(&request, Some((tokio::fs::File::from_std(file), bytes))).await?;
            if operation == ManagedOperation::Warmup {
                ensure!(reply.get("queued").is_some(), "warmup unavailable");
                return Ok(());
            }
            let attempt = reply["attempt_id"]
                .as_str()
                .with_context(|| format!("draft unavailable: {reply}"))?;
            ensure!(
                attempt.len() == 33
                    && attempt.starts_with('D')
                    && attempt[1..].bytes().all(|c| c.is_ascii_hexdigit()),
                "invalid draft ID"
            );
            loop {
                let command = Op::Result {
                    attempt: attempt.to_owned(),
                };
                let response: Value =
                    report::exchange(&report::request(ReportOperation::Proof { command })?, None)
                        .await?;
                if response["status"] == "preparing" {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
                if response["digest"].is_string() {
                    let root = PathBuf::from(
                        std::env::var_os("RIFT_DRAFT_RECEIPTS").context("no draft projection")?,
                    );
                    let receipt = crate::verification::read(&root.join(format!("{attempt}.json")))?;
                    ensure!(
                        receipt["rift_draft"] == attempt
                            && response["digest"]
                                == crate::verification::digest(&serde_json::to_vec(&receipt)?),
                        "draft projection changed"
                    );
                    println!("{receipt}");
                } else {
                    println!("{response}")
                }
                return Ok(());
            }
        }
        Action::Submit { goal, case, proof } => {
            let (file, bytes, digest) = snapshot::pack(&case, &proof)?;
            (
                Op::Submit {
                    goal: goal
                        .map(|g| g.strip_prefix('G').unwrap_or(&g).parse())
                        .transpose()?,
                    bytes,
                    digest,
                },
                Some((tokio::fs::File::from_std(file), bytes)),
            )
        }
    };
    let response: Value =
        report::exchange(&report::request(ReportOperation::Proof { command })?, body).await?;
    println!("{response}");
    ensure!(
        response.get("error").is_none() && response["accepted"] != false,
        "request rejected"
    );
    Ok(())
}

#[derive(Default)]
struct Index {
    accepted: BTreeMap<String, (String, Value)>,
    attempts: BTreeMap<String, Value>,
    verifying: HashMap<ArtifactId, Weak<Mutex<()>>>,
    workers: JoinSet<()>,
}
impl Index {
    // VERIFT's child releases its proof lock before the supervisor publishes
    // the checked theorem. Keep identical submissions ordered through that
    // publication. Each caller still gets its own policy, binding and receipt.
    fn verification_lock(&mut self, digest: ArtifactId, reuse: &str) -> Arc<Mutex<()>> {
        if reuse == "off" {
            return Arc::default();
        }
        self.verifying.retain(|_, lock| lock.strong_count() > 0);
        let slot = self.verifying.entry(digest).or_default();
        if let Some(lock) = slot.upgrade() {
            return lock;
        }
        let lock = Arc::default();
        *slot = Arc::downgrade(&lock);
        lock
    }

    fn retry(&self, id: &str, fingerprint: &str) -> Result<Option<Value>> {
        let Some((previous, reply)) = self.accepted.get(id) else {
            return Ok(None);
        };
        ensure!(
            previous == fingerprint,
            "request ID reused for different material"
        );
        Ok(Some(reply.clone()))
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventView {
    Journal { wait: bool },
    Notifications,
}

pub struct Service {
    paths: SessionPaths,
    engine: Engine,
    broker: Arc<Broker>,
    artifacts: Arc<ArtifactStore>,
    sink: EventSink,
    view: watch::Receiver<SolveSnapshot>,
    index: Mutex<Index>,
    offsets: std::sync::Mutex<BTreeMap<u64, u64>>,
}
impl Service {
    pub fn new(
        paths: SessionPaths,
        engine: Engine,
        broker: Arc<Broker>,
        artifacts: Arc<ArtifactStore>,
        sink: EventSink,
        view: watch::Receiver<SolveSnapshot>,
    ) -> Arc<Self> {
        Arc::new(Self {
            paths,
            engine,
            broker,
            artifacts,
            sink,
            view,
            index: Mutex::default(),
            offsets: Default::default(),
        })
    }
    pub async fn serve(self: Arc<Self>, socket: ReportSocket, stop: CancellationToken) {
        let (warm, cases) = mpsc::channel(3);
        let warm_stop = stop.child_token();
        let mut warm_workers = JoinSet::new();
        warm_workers.spawn(self.engine.clone().warm_worker(
            cases,
            self.paths.root.join("proof-warmup.jsonl"),
            warm_stop.clone(),
        ));
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _=stop.cancelled()=>break,
                _=clients.join_next(),if !clients.is_empty()=>{},
                stream=socket.listener.accept(),if clients.len()<12=>{
                    let Ok((mut stream,_))=stream else{break};
                    if !stream.peer_cred().is_ok_and(|c|c.uid()==rustix::process::geteuid().as_raw()){continue}
                    let server=self.clone();
                    let warm=warm.clone();
                    clients.spawn(async move{
                        // Never time out between Controller admission and starting
                        // the independent verification task. Only IO is timed.
                        let response=server.request(&mut stream, &warm).await.unwrap_or_else(|e|json!({"error":format!("{e:#}")}));
                        let _=tokio::time::timeout(crate::ipc::CONNECTION_TIMEOUT,framing::write(&mut stream,&response)).await;
                    });
                }
            }
        }
        warm_stop.cancel();
        clients.shutdown().await;
        let _ = warm_workers.join_next().await;
        let mut tasks = std::mem::take(&mut self.index.lock().await.workers);
        tasks.shutdown().await;
    }

    async fn request(
        self: &Arc<Self>,
        socket: &mut UnixStream,
        warm: &mpsc::Sender<WarmCase>,
    ) -> Result<Value> {
        let req = tokio::time::timeout(
            crate::ipc::CONNECTION_TIMEOUT,
            framing::read::<ReportRequest>(socket),
        )
        .await??
        .context("empty request")?;
        let state = self.view.borrow().clone();
        ensure!(
            req.protocol_version == PROTOCOL_VERSION
                && req.model_id == state.model_id
                && !req.request_id.is_empty()
                && req.request_id.len() <= 128,
            "wrong protocol, model or request ID"
        );
        let op = match req.operation {
            ReportOperation::Proof { command } => command,
            ReportOperation::Broker { command } => {
                let body = tokio::time::timeout(
                    crate::ipc::CONNECTION_TIMEOUT,
                    Broker::receive(&command, socket),
                )
                .await??;
                return self.broker.handle(true, command, body).await;
            }
            _ => bail!("operation unavailable on this channel"),
        };
        match op {
            Op::Status => {
                let index = self.index.lock().await;
                Ok(
                    json!({"session_id":state.session_id,"model_id":state.model_id,"sense":state.objective_sense,
                    "progress":state.effective,"goal":state.proof.goal,"policy":self.engine.settings,
                    "attempts":index.attempts.keys().rev().take(100).collect::<Vec<_>>() }),
                )
            }
            Op::Events { after, wait } => self.events(after, EventView::Journal { wait }).await,
            Op::Result { attempt } => self
                .index
                .lock()
                .await
                .attempts
                .get(&attempt)
                .cloned()
                .context("unknown attempt"),
            Op::Refute { claim, bytes } => {
                ensure!(bytes > 0 && bytes <= 256 << 20, "invalid solution size");
                let solution = tokio::time::timeout(
                    crate::ipc::CONNECTION_TIMEOUT,
                    self.artifacts
                        .receive(ArtifactKind::Solution, bytes, socket),
                )
                .await??;
                let mut index = self.index.lock().await;
                let fingerprint = format!("refute:{}:{solution}", claim.0);
                if let Some(r) = index.retry(&req.request_id, &fingerprint)? {
                    return Ok(r);
                }
                let r = self
                    .sink
                    .request(Event::RefutationSubmitted {
                        claim_id: claim,
                        solution,
                    })
                    .await?
                    .await?;
                let reply = json!({"claim_id":r.id,"accepted":r.disposition==ClaimDisposition::Accepted,"detail":r.detail});
                index
                    .accepted
                    .insert(req.request_id, (fingerprint, reply.clone()));
                Ok(reply)
            }
            Op::Managed {
                bytes,
                digest,
                operation,
                scope,
            } => {
                let file = tokio::time::timeout(
                    crate::ipc::CONNECTION_TIMEOUT,
                    receive_snapshot(socket, bytes),
                )
                .await??;
                if operation == ManagedOperation::Warmup {
                    let queued = self.engine.settings.reuse != "off"
                        && scope.reuse != "off"
                        && scope.policy["reuse"] != "off"
                        && scope.prefetch.is_none()
                        && warm
                            .try_send(WarmCase {
                                file,
                                scope,
                                job: Job {
                                    model: self.paths.model(),
                                    id: state.model_id,
                                    sense: state.objective_sense,
                                    requested: None,
                                    attempt: Attempt {
                                        id: req.request_id,
                                        goal: 0,
                                        snapshot: digest,
                                    },
                                },
                            })
                            .is_ok();
                    return Ok(json!({"queued": queued}));
                }
                let mut index = self.index.lock().await;
                let fingerprint = format!(
                    "managed:{operation:?}:{digest}:{}",
                    crate::verification::digest(&serde_json::to_vec(&scope)?)
                );
                if let Some(reply) = index.retry(&req.request_id, &fingerprint)? {
                    return Ok(reply);
                }
                let id = format!("D{}", uuid::Uuid::new_v4().simple());
                let path = self.paths.root.join("drafts").join(&id);
                std::fs::create_dir_all(path.parent().unwrap())?;
                let destination = path.clone();
                ensure!(
                    scope.prefetch.is_some() == (operation == ManagedOperation::Prefetch),
                    "inconsistent solver request"
                );
                tokio::task::spawn_blocking(move || {
                    snapshot::unpack_inputs(
                        file,
                        &destination,
                        digest,
                        operation != ManagedOperation::Prefetch,
                    )
                })
                .await??;
                let reply = json!({"attempt_id":id,"status":"preparing","draft":true,"operation":operation});
                self.sink
                    .proof_updates
                    .draft(self.sink.clock.elapsed(), &reply);
                index
                    .accepted
                    .insert(req.request_id, (fingerprint, reply.clone()));
                index.attempts.insert(id.clone(), reply.clone());
                let server = self.clone();
                let job = Job {
                    model: self.paths.model(),
                    id: state.model_id,
                    sense: state.objective_sense,
                    requested: None,
                    attempt: Attempt {
                        id: id.clone(),
                        goal: 0,
                        snapshot: digest,
                    },
                };
                let lock = (operation == ManagedOperation::Verify)
                    .then(|| index.verification_lock(digest, &scope.reuse));
                while index.workers.try_join_next().is_some() {}
                index.workers.spawn(async move {
                    let guard = match lock {
                        Some(lock) => Some(lock.lock_owned().await),
                        None => None,
                    };
                    let result = server
                        .engine
                        .managed_draft(
                            job,
                            &path,
                            operation,
                            &scope,
                            &server.paths.draft_receipts(),
                        )
                        .await;
                    drop(guard);
                    let mut outcome = result.unwrap_or_else(|e| {
                        json!({
                            "status":"unverified","draft":true,"diagnostic":format!("{e:#}")
                        })
                    });
                    outcome["operation"] = json!(operation);
                    outcome["attempt_id"] = json!(id);
                    server
                        .sink
                        .proof_updates
                        .draft(server.sink.clock.elapsed(), &outcome);
                    server.index.lock().await.attempts.insert(id, outcome);
                });
                Ok(reply)
            }
            Op::Submit {
                goal,
                bytes,
                digest,
            } => {
                let file = tokio::time::timeout(
                    crate::ipc::CONNECTION_TIMEOUT,
                    receive_snapshot(socket, bytes),
                )
                .await??;
                let mut index = self.index.lock().await;
                let fingerprint = format!("submit:{goal:?}:{digest}");
                if let Some(r) = index.retry(&req.request_id, &fingerprint)? {
                    return Ok(r);
                }
                let id = format!("A{}", uuid::Uuid::new_v4().simple());
                let path = self.paths.root.join("submissions").join(&id);
                std::fs::create_dir_all(path.parent().unwrap())?;
                let destination = path.clone();
                let requested = tokio::task::spawn_blocking(move || {
                    snapshot::unpack(file, &destination, digest)?;
                    if let Some(g) = goal {
                        return Ok(state
                            .proof
                            .goal
                            .filter(|active| active.id == g)
                            .context("stale goal")?
                            .requested);
                    }
                    let case = crate::verification::read(&destination.join("case/case.json"))?;
                    crate::verification::requested_claim(&case["claim"])
                })
                .await??;
                let submission = match goal {
                    Some(g) => Event::ProofSubmitted {
                        attempt: Attempt {
                            id: id.clone(),
                            goal: g,
                            snapshot: digest,
                        },
                    },
                    None => Event::ProofOffered {
                        attempt_id: id.clone(),
                        snapshot: digest,
                        requested: requested.clone(),
                    },
                };
                let ack = self.sink.request(submission).await?.await?;
                ensure!(
                    ack.disposition == ClaimDisposition::Accepted,
                    "proof admission closed"
                );
                let attempt = Attempt {
                    id: id.clone(),
                    goal: goal.unwrap_or(ack.id.0),
                    snapshot: digest,
                };
                let reply = json!({"attempt_id":id,"status":"verifying","goal":attempt.goal,"requested":requested});
                index
                    .accepted
                    .insert(req.request_id, (fingerprint, reply.clone()));
                index.attempts.insert(id.clone(), reply.clone());
                let server = self.clone();
                let job = Job {
                    model: self.paths.model(),
                    id: state.model_id,
                    sense: state.objective_sense,
                    requested,
                    attempt: attempt.clone(),
                };
                let lock = index.verification_lock(digest, &self.engine.settings.reuse);
                while index.workers.try_join_next().is_some() {}
                index.workers.spawn(async move{
                    let mut watch=server.view.clone();
                    let mut runner=JoinSet::new();
                    let host=server.clone();
                    runner.spawn(async move {
                        // Waiting is cancellable when this particular goal closes.
                        let _guard = lock.lock().await;
                        host.engine.verify(&job,&host.paths.root,Mode::Verify(&path)).await
                    });
                    let outcome=tokio::select!{
                        r=runner.join_next()=>r.unwrap().map_err(anyhow::Error::from).and_then(|r|r),
                        _=watch.wait_for(|s|s.proof.goal.as_ref().map(|g|g.id)!=goal), if goal.is_some()=>Err(anyhow::anyhow!("goal invalidated")),
                    };
                    let (receipt,diagnostic)=match outcome{Ok(r)=>(Some(Box::new(r)),None),Err(e)=>(None,Some(format!("{e:#}")))};
                    let result=json!({"attempt_id":id,"status":if receipt.is_some(){"accepted"}else{"unverified"},"diagnostic":diagnostic,"receipt":receipt.as_ref().map(|r|&r.receipt)});
                    let _=server.sink.event(Event::ProofChecked{attempt,receipt,diagnostic}).await;
                    server.index.lock().await.attempts.insert(id,result);
                });
                Ok(reply)
            }
        }
    }
}

impl Service {
    pub(crate) async fn events(&self, after: u64, view: EventView) -> Result<Value> {
        let wait = matches!(view, EventView::Journal { wait: true });
        let path = self.paths.root.join("events.jsonl");
        let start = tokio::time::Instant::now();
        let mut file = tokio::io::BufReader::new(tokio::fs::File::open(path).await?);
        // Sparse bounded offsets accelerate long waits without replacing the
        // source of truth. Any older cursor can still replay from the journal.
        let mut offset = self
            .offsets
            .lock()
            .unwrap()
            .range(..=after)
            .next_back()
            .map_or(0, |(_, p)| *p);
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        let mut items = Vec::new();
        let mut total = 0;
        let mut line = String::new();
        loop {
            if file.read_line(&mut line).await? == 0 {
                if !items.is_empty() || !wait || start.elapsed() > Duration::from_secs(60) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            if !line.ends_with('\n') {
                continue;
            }
            offset += line.len() as u64;
            let mut v: Value = serde_json::from_str(&line)?;
            line.clear();
            let seq = v["id"].as_u64().context("missing host sequence")?;
            if seq.is_multiple_of(128) {
                let mut offsets = self.offsets.lock().unwrap();
                offsets.insert(seq, offset);
                if offsets.len() > 4096 {
                    offsets.pop_first();
                }
            }
            if seq <= after {
                continue;
            }
            self.describe(&mut v, view);
            let n = v.to_string().len();
            if n > 48000 {
                v = json!({"id":v["id"],"type":v["type"],"detail":"large event archived"})
            }
            if total + n > 60000 && !items.is_empty() {
                break;
            }
            total += n;
            items.push(v);
        }
        Ok(json!({"events":items}))
    }

    fn describe(&self, v: &mut Value, projection: EventView) {
        let view = self.view.borrow();
        let min = view.objective_sense == rift_core::bounds::ObjectiveSense::Minimize;
        let mut messages = Vec::<String>::new();
        match v["type"].as_str().unwrap_or_default() {
            "session_started" if projection != EventView::Notifications => {
                messages.push("求解已开始，可随时直接提交证明。".into());
                v["model"] = json!(self.paths.model());
                v["sense"] = json!(view.objective_sense);
            }
            "adaptive_finished" => messages.push(
                "Adaptive Agent 已完成工作。你仍可查阅它的工作区、材料、计算结果和已有的研究记录。"
                    .into(),
            ),
            "proof_checked" => {
                let id = v["attempt"]["id"].as_str().unwrap_or_default();
                let status = if v["receipt"].is_null() {
                    "未能证明该结论"
                } else {
                    "已证明该结论"
                };
                messages.push(format!("提交 {id} 已核验，本次提交{status}。"));
                v["receipt"] = v["receipt"]["receipt_id"].clone();
            }
            "observer_report" | "token_usage_updated" | "runtime_failed" | "proof_exited" => {
                *v = json!({"id":v["id"],"type":v["type"],"elapsed_ms":v["elapsed_ms"]});
            }
            _ => {}
        }
        if v["type"] == "lane_exited" {
            v["exit"]["detail"] = Value::Null;
        }
        projection.describe_effects(v, min, &mut messages);
        if let Some(id) = v["evidence"]
            .as_str()
            .or_else(|| v["claim"]["evidence"].as_str())
            .or_else(|| v["artifact"].as_str())
        {
            v["material"] = json!(self.paths.artifacts.join("evidence").join(id));
        }
        if !messages.is_empty() {
            v["messages"] = json!(messages);
        }
    }
}

impl EventView {
    pub(crate) fn describe_effects(self, v: &Value, min: bool, messages: &mut Vec<String>) {
        for effect in v["effects"].as_array().into_iter().flatten() {
            match effect["type"].as_str().unwrap_or_default() {
                "bound_submitted" => {
                    let id = &effect["claim_id"];
                    let source = effect["lane"].as_str().unwrap_or_default();
                    // Only suppress the bound notice, never other effects in
                    // the same event. Explicit journal reads keep every fact.
                    if self == EventView::Notifications && source == "baseline" {
                        continue;
                    }
                    let value = effect["value"].as_str().unwrap_or_default();
                    let direction = if min { "下界" } else { "上界" };
                    messages.push(format!(
                        "{source} 提交了全局{direction} {value}，断言编号为 C{id}。"
                    ));
                }
                "proof_goal_issued" => {
                    let goal = &effect["goal"];
                    let id = &goal["id"];
                    let statement = match goal["requested"].as_str() {
                        None => "请证明原模型不存在可行解。".into(),
                        Some(t) => format!(
                            "请证明对原模型的任意可行解 x，都有 f(x) {} {t}。证明同一方向上更强的全局界也满足要求。",
                            if min { ">=" } else { "<=" }
                        ),
                    };
                    messages.push(format!(
                        "证明目标 G{id} 已发布。{statement}该目标在有效期内保持不变。"
                    ));
                }
                "proof_goal_invalidated" => messages.push(format!(
                    "反例 C{1} 已使目标 G{0} 失效。",
                    effect["goal"], effect["witness"]
                )),
                _ => {}
            }
        }
    }
}

async fn receive_snapshot(socket: &mut UnixStream, bytes: u64) -> Result<std::fs::File> {
    ensure!(bytes > 0 && bytes <= 512 << 20, "invalid snapshot size");
    let mut file = tokio::fs::File::from_std(tempfile::tempfile()?);
    ensure!(
        tokio::io::copy(&mut socket.take(bytes), &mut file).await? == bytes,
        "incomplete submission"
    );
    file.rewind().await?;
    Ok(file.into_std().await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[tokio::test]
    async fn concurrent_verification_waits_for_identical_snapshot_only() {
        let mut index = Index::default();
        let digest = ArtifactId::of(b"original");
        let different = ArtifactId::of(b"updated proof");
        let draft = index.verification_lock(digest, "only").lock_owned().await;
        let formal = index.verification_lock(digest, "authorized");
        assert!(formal.try_lock().is_err());
        assert!(
            index
                .verification_lock(different, "authorized")
                .try_lock()
                .is_ok()
        );
        assert!(index.verification_lock(digest, "off").try_lock().is_ok());
        drop(draft);
        assert!(formal.try_lock().is_ok());
        drop(formal);
        let _next = index.verification_lock(different, "authorized");
        assert_eq!(index.verifying.len(), 1);
    }

    #[test]
    fn proof_cli_exposes_submission_but_no_alternate_draft_api() {
        let help = Cli::command().render_long_help().to_string();
        assert!(help.contains("submit"));
        assert!(!help.contains("draft") && !help.contains("managed"));
        assert!(
            Cli::try_parse_from(["rift-proof", "draft", "--case", "case", "--proof", "proof"])
                .is_err()
        );
        assert!(
            serde_json::from_value::<Op>(json!({"action":"draft","bytes":1,
            "digest":"0".repeat(64),"solve":true,"check":false,"managed":null}))
            .is_err()
        );
        let prompt = include_str!("../../../prompts/proof-session.md");
        assert!(prompt.contains("session.check_lean(") && prompt.contains("session.verify("));
        assert!(prompt.contains("session.prefetch(") && prompt.contains("rift_broker.cp_model("));
        assert!(prompt.contains("CpSatGlobal") && !prompt.contains("rift-proof draft"));
        let adaptive = include_str!("../../../prompts/environment.md");
        assert!(adaptive.contains("solver.solve(model)") && adaptive.contains("rift_task_id"));
        assert!(!adaptive.contains("VERIFT") && !adaptive.contains("Proof Agent"));
    }
}
