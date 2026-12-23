//! Session-local authority for mathematical solver premises. Only a successful
//! child of this service can add a record. No discovery from paths or receipts.
mod register;
#[cfg(test)]
mod tests;
mod verify;
use register::Binding;

use super::*;
use rift_core::SessionId;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufRead},
    sync::{Arc, Mutex},
};
use tokio::{
    sync::{Semaphore, mpsc},
    task::JoinSet,
};

pub(crate) struct Job {
    pub id: String,
    pub backend: String,
    pub options: Value,
    pub term: Value,
    pub snapshot: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    version: u32,
    #[serde(flatten)]
    binding: Binding,
    session_id: SessionId,
    request_id: String,
    solver: String,
    solver_version: String,
    options: Value,
    adapter_hash: String,
    model_hash: String,
    backend_model_hash: String,
    native_hash: String,
    raw: Raw,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    status: String,
    native_status: String,
    best_bound: Option<String>,
    bound_source: Option<String>,
    // Neither the incumbent nor its objective is a source of dual information.
}

struct Record {
    receipt: Receipt,
    receipt_hash: String,
    snapshot: PathBuf,
    sense: String,
    offset: String,
}

pub(crate) fn sha(path: &Path) -> Result<String> {
    ensure!(path.symlink_metadata()?.is_file(), "expected regular file");
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn adapter_hash() -> String {
    format!(
        "{:x}",
        Sha256::digest(include_bytes!("../../../../../lean/solver.py"))
    )
}

impl Record {
    fn check_snapshot(&self) -> Result<()> {
        ensure!(
            self.snapshot.symlink_metadata()?.is_file(),
            "missing solver snapshot"
        );
        let mut hash = blake3::Hasher::new();
        io::copy(&mut fs::File::open(&self.snapshot)?, &mut hash)?;
        ensure!(
            hash.finalize().to_hex().as_str() == self.receipt.binding.snapshot_hash,
            "altered solver snapshot"
        );
        Ok(())
    }

    fn validate(&self, dir: &Path, session: SessionId) -> Result<()> {
        let r = &self.receipt;
        let (version, actual, native) = match r.solver.as_str() {
            "highs" => ("1.16.1", "backend.mps", "native.json"),
            "cpSat" => ("9.15.6755", "backend.bin", "native.txt"),
            _ => anyhow::bail!("unknown solver"),
        };
        ensure!(
            r.version == 1
                && r.session_id == session
                && r.solver_version == version
                && r.adapter_hash == adapter_hash(),
            "wrong session, adapter or solver version"
        );
        let b = &r.binding;
        ensure!(
            b.model_key
                == register::model_key(
                    &b.library_hash,
                    &r.solver,
                    &b.declarations_hash,
                    &b.application_hash
                ),
            "inconsistent model binding"
        );
        for (name, expected) in [
            ("receipt.json", &self.receipt_hash),
            ("model.jsonl", &r.model_hash),
            (actual, &r.backend_model_hash),
            (native, &r.native_hash),
        ] {
            ensure!(
                &sha(&dir.join(name))? == expected,
                "altered solver record: {name}"
            );
        }
        Ok(())
    }

    fn read(
        job: &Job,
        input: &Path,
        binding: &Binding,
        dir: &Path,
        session: SessionId,
    ) -> Result<Self> {
        let receipt_path = dir.join("receipt.json");
        let receipt: Receipt =
            serde_json::from_reader(io::BufReader::new(fs::File::open(&receipt_path)?))?;
        ensure!(
            receipt.request_id == job.id
                && receipt.options == job.options
                && receipt.solver == job.backend
                && receipt.model_hash == sha(input)?
                && &receipt.binding == binding,
            "solver request mismatch"
        );
        let line = io::BufReader::new(fs::File::open(input)?)
            .lines()
            .next()
            .context("empty model")??;
        let (tag, version, sense, offset, _, _): (String, u32, String, String, u64, u64) =
            serde_json::from_str(&line)?;
        let expected = if job.backend == "highs" {
            "rift-linear"
        } else {
            "rift-cp"
        };
        ensure!(
            tag == expected && version == 1 && matches!(sense.as_str(), "min" | "max"),
            "wrong model format or sense"
        );
        let record = Self {
            receipt,
            receipt_hash: sha(&receipt_path)?,
            snapshot: job.snapshot.clone(),
            sense,
            offset,
        };
        record.check_snapshot()?;
        record.validate(dir, session)?;
        Ok(record)
    }
}

pub(crate) struct Service {
    exporter: Mutex<Option<register::Exporter>>,
    pub(super) session: SessionId,
    python: PathBuf,
    root: PathBuf,
    backends: String,
    threads: u32,
    pub(super) library_hash: String,
    records: Mutex<Vec<Arc<Record>>>,
}

impl Service {
    pub(crate) fn new(
        session: SessionId,
        python: PathBuf,
        root: PathBuf,
        backends: String,
        threads: u32,
        library_hash: String,
    ) -> Self {
        Self {
            exporter: Mutex::default(),
            session,
            python,
            root,
            backends,
            threads,
            library_hash,
            records: Mutex::default(),
        }
    }

    fn published(&self) -> PathBuf {
        self.root.join("solves")
    }

    async fn reserve<'a>(
        &self,
        job: &Job,
        budget: &'a Semaphore,
    ) -> Result<tokio::sync::SemaphorePermit<'a>> {
        ensure!(
            matches!(job.backend.as_str(), "highs" | "cpSat")
                && self.backends.split(',').any(|b| b == job.backend),
            "backend not authorized"
        );
        let threads: u32 = job.options["threads"]
            .as_u64()
            .context("missing threads")?
            .try_into()?;
        ensure!(
            (1..=self.threads).contains(&threads),
            "thread budget exceeded"
        );
        Ok(budget.acquire_many(threads).await?)
    }
}

impl Replay {
    async fn solve(&self, job: Job, resources: &Resources, budget: &Semaphore) -> Result<()> {
        let _permit = self.solvers.reserve(&job, budget).await?;
        let threads = job.options["threads"].as_u64().context("missing threads")?;
        let ms = job.options["timeLimitMs"]
            .as_u64()
            .context("missing time limit")?;
        let stage = tempfile::tempdir_in(self.root.parent().context("missing session root")?)?;
        let snapshot = stage.path().join("snapshot");
        fs::create_dir(&snapshot)?;
        let binding = self.register(&job, &snapshot, resources).await?;
        let input = snapshot.join("exports/model.jsonl");
        if crate::design::orchestration() {
            let original = self
                .root
                .parent()
                .context("missing session root")?
                .join("bindings/original.jsonl");
            let expanded = input.clone();
            tokio::task::spawn_blocking(move || {
                crate::compare::match_files(&original, &expanded).map(|_| ())
            })
            .await??;
        }
        let adapter = self.root.join("solver.py");
        ensure!(sha(&adapter)? == adapter_hash(), "solver adapter changed");
        let mut cmd = Command::new(&self.solvers.python);
        cmd.current_dir(stage.path())
            .env_clear()
            .env("RIFT_MODEL_BACKENDS", &self.solvers.backends)
            .env("RIFT_SOLVER_THREADS", self.solvers.threads.to_string())
            .env("RIFT_SOLVER_ARTIFACTS", stage.path())
            .env("RIFT_HOST_REQUEST", &job.id)
            .env("RIFT_HOST_BINDING", serde_json::to_string(&binding)?)
            .env("RIFT_HOST_SESSION", self.solvers.session.to_string())
            .env("RIFT_PUBLISHED_ROOT", self.solvers.published())
            .env("OPENBLAS_NUM_THREADS", "1")
            .env("OMP_NUM_THREADS", threads.to_string())
            .args(["-I", "-B"])
            .arg(adapter)
            .arg(&job.backend)
            .arg(job.options.to_string())
            .arg(&input);
        // Overall session cancellation also drops the child and its process group.
        let deadline = Duration::from_millis(ms).saturating_add(Duration::from_secs(120));
        let (status, out, err) =
            capture_with(cmd, deadline, |cmd| resources.spawn(cmd, Role::Adaptive)).await?;
        ensure!(status.success(), "solver exited {status}: {out}{err}");
        let session = self.solvers.session;
        let dir = stage.path().join(&job.id);
        let dest = self.solvers.published().join(&job.id);
        let record = tokio::task::spawn_blocking(move || {
            let record = Record::read(&job, &input, &binding, &dir, session)?;
            for file in fs::read_dir(&dir)? {
                fs::set_permissions(file?.path(), fs::Permissions::from_mode(0o444))?;
            }
            Ok::<_, anyhow::Error>(record)
        })
        .await??;
        // Hold the lock across publication: a client can submit as soon as the
        // directory is visible, but cannot race the registry update.
        let mut records = self.solvers.records.lock().unwrap();
        fs::rename(stage.path().join(&record.receipt.request_id), &dest)?;
        records.push(Arc::new(record));
        Ok(())
    }

    pub(crate) async fn run_solvers(
        self,
        mut jobs: mpsc::Receiver<Job>,
        resources: Arc<Resources>,
        mut idle: mpsc::UnboundedReceiver<u64>,
        sink: &EventSink,
    ) {
        let budget = Arc::new(Semaphore::new(self.solvers.threads as usize));
        let mut running = JoinSet::new();
        let mut pending_idle = None;
        loop {
            // Only blocked turns request this barrier. A background solve may
            // still be producing a receipt after the Codex turn has ended.
            if let Some(block) = pending_idle
                && running.is_empty()
                && jobs.is_empty()
            {
                pending_idle = None;
                if sink.event(Event::AdaptiveIdle { block }).await.is_err() {
                    break;
                }
            }
            tokio::select! {
                _ = running.join_next(), if !running.is_empty() => {}
                Some(block) = idle.recv() => pending_idle = Some(block),
                job = jobs.recv(), if running.len() < 8 => {
                    let Some(job) = job else { break };
                    let service = self.clone();
                    let budget = budget.clone();
                    let resources = resources.clone();
                    running.spawn(async move {
                        let error = service.solvers.published().join(format!("{}.error", job.id));
                        if let Err(e) = service.solve(job, &resources, &budget).await {
                            let _ = crate::session::atomic_write(&error, |f| writeln!(f, "{e:#}"));
                        }
                    });
                }
            }
        }
        running.shutdown().await;
    }
}
