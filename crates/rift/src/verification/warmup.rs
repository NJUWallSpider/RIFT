//! A bounded, best-effort queue outside the draft and Controller work queues.
//! Only the trusted worker writes VERIFT's per-solve store. Readers can miss
//! while a build is running, but never wait for the warmup task or its lock.
use super::{Engine, Job, private_temp, read, snapshot};
use crate::runtime::{process::GRACE, resources::Role};
use anyhow::{Context, Result, ensure};
use rift_core::protocol::DraftScope;
use serde_json::{Value, json};
use std::{
    collections::HashSet, fs::File, io::Write, path::PathBuf, process::Stdio, time::Instant,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(crate) struct WarmCase {
    pub job: Job,
    pub file: File,
    pub scope: Box<DraftScope>,
}

impl Engine {
    pub(crate) async fn warm_worker(
        self,
        mut cases: mpsc::Receiver<WarmCase>,
        log: PathBuf,
        stop: CancellationToken,
    ) {
        if self.settings.reuse == "off" {
            return;
        }
        let mut log = File::create_new(log).ok();
        let mut completed = HashSet::new();
        let mut next = None;
        loop {
            if stop.is_cancelled() {
                return;
            }
            let start = Instant::now();
            let case = next
                .as_ref()
                .map(|item: &WarmCase| item.job.attempt.snapshot);
            let result = self.warm_one(next.take(), &stop).await;
            let mut row = match result {
                Ok(info) => {
                    if let Some(id) = case {
                        completed.insert(id);
                    }
                    info
                }
                Err(e) => {
                    json!({"status":"skipped","reason":e.to_string().chars().take(300).collect::<String>()})
                }
            };
            row["elapsed_ms"] = json!(start.elapsed().as_millis());
            row["case"] = json!(case);
            if let Some(log) = &mut log {
                let _ = writeln!(log, "{row}");
            }
            loop {
                let item = tokio::select! {
                    biased;
                    _ = stop.cancelled() => return,
                    item = cases.recv() => item,
                };
                let Some(item) = item else { return };
                if !completed.contains(&item.job.attempt.snapshot) {
                    next = Some(item);
                    break;
                }
            }
        }
    }

    async fn warm_one(&self, input: Option<WarmCase>, stop: &CancellationToken) -> Result<Value> {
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
        let mut process = self.resources.spawn(cmd, Role::Proof)?;
        // Closing stdin tells VERIFT to stop and reap its nested Lean group.
        let pipe = process
            .child
            .stdin
            .take()
            .context("missing cancellation pipe")?;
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
