//! A bounded, best-effort queue outside the draft and Controller work queues.
//! The verifier joins an active build for the same goal through the private
//! store. It never waits for an unrelated case in this queue.
use super::{Engine, Job, private_temp, read, snapshot};
use crate::runtime::process::GRACE;
use anyhow::{Context, Result, ensure};
use rift_core::{ArtifactId, controller::Candidate, protocol::DraftScope, state::SolveSnapshot};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::File,
    io::Write,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

pub(crate) struct WarmCase {
    pub job: Job,
    pub file: File,
    pub scope: Box<DraftScope>,
}

struct Ticket {
    id: ArtifactId,
    cancel: CancellationToken,
    case: Option<WarmCase>,
}

/// Only the latest distinct prepared case needs speculative work. Never
/// interrupt library preload or an actual verification when replacing it.
#[derive(Default)]
pub(crate) struct WarmQueue {
    state: Mutex<QueueState>,
    ready: Notify,
}

#[derive(Default)]
struct QueueState {
    latest: Option<Ticket>,
    completed: HashSet<ArtifactId>,
}

impl WarmQueue {
    pub fn schedule(&self, item: WarmCase) {
        let id = item.job.attempt.snapshot;
        let mut state = self.state.lock().unwrap();
        if state.completed.contains(&id) {
            return;
        }
        if let Some(old) = state.latest.as_ref() {
            if old.id == id && !old.cancel.is_cancelled() {
                return;
            }
            old.cancel.cancel();
        }
        state.latest = Some(Ticket {
            id,
            cancel: CancellationToken::new(),
            case: Some(item),
        });
        self.ready.notify_one();
    }

    pub fn cancel(&self, id: ArtifactId) {
        let mut slot = self.state.lock().unwrap();
        if let Some(old) = slot.latest.as_ref()
            && old.id == id
        {
            old.cancel.cancel();
            slot.latest = None;
        }
    }

    async fn next(&self) -> (WarmCase, CancellationToken) {
        loop {
            self.ready.notified().await;
            if let Some(ticket) = self.state.lock().unwrap().latest.as_mut()
                && let Some(item) = ticket.case.take()
            {
                return (item, ticket.cancel.clone());
            }
        }
    }
}

pub(crate) async fn wait_for_conflict(
    mut view: watch::Receiver<SolveSnapshot>,
    requested: Option<&str>,
) -> Candidate {
    loop {
        if let Some(value) = view.borrow_and_update().assess_proof(requested)
            && value.conflict
        {
            return value;
        }
        if view.changed().await.is_err() {
            return std::future::pending().await;
        }
    }
}

impl Engine {
    pub(crate) async fn warm_worker(
        self,
        cases: Arc<WarmQueue>,
        view: watch::Receiver<SolveSnapshot>,
        log: PathBuf,
        stop: CancellationToken,
    ) {
        if self.settings.reuse == "off" {
            return;
        }
        let mut log = File::create_new(log).ok();
        let started = Instant::now();
        let library = self.warm_one(None, &stop).await;
        write_log(&mut log, None, started, library);
        loop {
            let (item, cancel) = tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                next = cases.next() => next,
            };
            let id = item.job.attempt.snapshot;
            let started = Instant::now();
            let requested = item.job.requested.clone();
            let run = self.warm_one(Some(item), &cancel);
            tokio::pin!(run);
            let outcome = tokio::select! {
                biased;
                _ = stop.cancelled() => Err("solve stopped"),
                _ = cancel.cancelled() => Err("superseded or cancelled"),
                _ = wait_for_conflict(view.clone(), requested.as_deref()) => Err("incumbent conflict"),
                result = &mut run => Ok(result),
            };
            let result = match outcome {
                Ok(result) => result,
                Err(reason) => {
                    // Let warm_one close stdin and wait for the whole process group.
                    cancel.cancel();
                    let _ = run.await;
                    Err(anyhow::anyhow!(reason))
                }
            };
            if result.is_ok() {
                cases.state.lock().unwrap().completed.insert(id);
            } else {
                cancel.cancel();
            }
            write_log(&mut log, Some(id), started, result);
        }
    }

    async fn warm_one(&self, input: Option<WarmCase>, stop: &CancellationToken) -> Result<Value> {
        ensure!(!stop.is_cancelled(), "cancelled");
        let temp = private_temp()?;
        let dir = temp.path().join("worker");
        let mut cmd = if let Some(WarmCase {
            mut job,
            file,
            scope,
        }) = input
        {
            let path = temp.path().join("inputs");
            let target = path.clone();
            let digest = job.attempt.snapshot;
            tokio::task::spawn_blocking(move || {
                snapshot::unpack_inputs(file, &target, digest, false)
            })
            .await??;
            tokio::select! {
                _ = stop.cancelled() => anyhow::bail!("cancelled"),
                result = self.pin_draft(&mut job, &path, &scope, &dir) => result?,
            };
            let mut cmd = self.verift(&dir)?;
            // Never pass --proof-dir or trust submissions as helpers.
            cmd.args(["--reuse", &scope.reuse, "start", "--case"])
                .arg(path.join("case/case.json"));
            cmd
        } else {
            std::fs::create_dir(&dir)?;
            let mut cmd = self.command(&self.binary, &dir)?;
            cmd.args(["--json", "start"]);
            cmd
        };
        let output = dir.join("start.json");
        cmd.env("VERIFT_RIFT_WARMUP", "1")
            .stdin(Stdio::piped())
            .stdout(File::create_new(&output)?)
            .stderr(Stdio::null());
        let mut process = self.resources.spawn_supervisor(cmd)?;
        // Closing stdin tells VERIFT to stop and reap its nested Lean group.
        let pipe = process.stdin.take().context("missing cancellation pipe")?;
        let status = tokio::select! {
            biased;
            _ = stop.cancelled() => {
                drop(pipe);
                let _ = tokio::time::timeout(GRACE, process.wait()).await;
                anyhow::bail!("cancelled")
            }
            status = process.wait() => status?,
        };
        let report = read(&output)?;
        ensure!(
            status.success() && report["status"] == "ready" && report["warmup"].is_object(),
            "preload failed ({status}, {})",
            report["code"]
        );
        Ok(
            json!({"status":"ready", "warmup":report["warmup"], "statement_id":report["statement_id"]}),
        )
    }
}

fn write_log(
    log: &mut Option<File>,
    case: Option<ArtifactId>,
    start: Instant,
    result: Result<Value>,
) {
    if let Some(log) = log {
        let mut row = result.unwrap_or_else(|e|json!({"status":"skipped","reason":e.to_string().chars().take(300).collect::<String>()}));
        row["elapsed_ms"] = json!(start.elapsed().as_millis());
        row["case"] = json!(case);
        let _ = writeln!(log, "{row}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rift_core::{ModelId, bounds::ObjectiveSense, proof::Attempt};

    fn case(key: &[u8]) -> WarmCase {
        WarmCase {
            job: Job {
                model: "m".into(),
                id: ModelId::of(b"m"),
                sense: ObjectiveSense::Minimize,
                requested: Some("1".into()),
                attempt: Attempt {
                    id: "warm".into(),
                    goal: 0,
                    snapshot: ArtifactId::of(key),
                },
            },
            file: tempfile::tempfile().unwrap(),
            scope: Box::new(DraftScope {
                expected: Value::Null,
                policy: Value::Null,
                reuse: "authorized".into(),
                prefetch: None,
            }),
        }
    }

    #[tokio::test]
    async fn identical_work_joins_and_only_matching_obsolete_work_stops() {
        let q = WarmQueue::default();
        q.schedule(case(b"old"));
        let (_, old) = q.next().await;
        q.schedule(case(b"old"));
        assert!(!old.is_cancelled());
        q.schedule(case(b"intermediate"));
        q.schedule(case(b"new"));
        assert!(old.is_cancelled());
        let (job, new) = q.next().await;
        assert_eq!(job.job.attempt.snapshot, ArtifactId::of(b"new"));
        q.cancel(ArtifactId::of(b"old"));
        assert!(!new.is_cancelled());
        q.cancel(ArtifactId::of(b"new"));
        assert!(new.is_cancelled());
        q.schedule(case(b"new"));
        assert!(!q.next().await.1.is_cancelled());
    }
}
