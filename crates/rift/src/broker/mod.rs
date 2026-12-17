//! One broker per solve. The Adaptive process can submit data and read snapshots,
//! but only host workers can publish facts used by the independent verifier.
use crate::{
    config::SolveConfig,
    report,
    runtime::{
        Clock,
        resources::{Resources, Role},
    },
    session::SessionPaths,
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId,
    protocol::{BrokerCommand as Op, BrokerPart as Part, ReportOperation},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    net::UnixStream,
    process::Command,
    sync::Semaphore,
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

const LIMIT: u64 = 64 << 20;
const CHUNK: u64 = 15_000; // even decimal byte arrays fit a control frame

#[derive(clap::Subcommand)]
pub enum Action {
    Submit {
        path: PathBuf,
    },
    #[command(hide = true)]
    Solve {
        path: PathBuf,
    },
    /// List up to 256 task IDs, ordered by ID.
    List {
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    Result {
        task: String,
        /// Include the native solver response for a completed task.
        #[arg(long)]
        full: bool,
    },
    Model {
        task: String,
        // Compatibility with the v0.2 client. Models are always reassembled.
        #[arg(long, hide = true)]
        full: bool,
    },
    Fact {
        id: String,
    },
}

async fn call(command: Op, body: Option<(tokio::fs::File, u64)>) -> Result<Value> {
    let value: Value =
        report::exchange(&report::request(ReportOperation::Broker { command })?, body).await?;
    ensure!(value.get("error").is_none(), "broker: {}", value["error"]);
    Ok(value)
}

async fn read(id: String, part: Part) -> Result<String> {
    let mut bytes = Vec::new();
    loop {
        let offset = bytes.len() as u64;
        let reply = call(
            Op::Read {
                id: id.clone(),
                part,
                offset,
            },
            None,
        )
        .await?;
        ensure!(reply["offset"] == offset, "invalid chunk");
        let chunk: Vec<u8> = serde_json::from_value(reply["bytes"].clone())?;
        ensure!(
            offset + chunk.len() as u64 <= LIMIT,
            "oversized broker response"
        );
        bytes.extend_from_slice(&chunk);
        if chunk.len() < CHUNK as usize {
            return Ok(String::from_utf8(bytes)?);
        }
    }
}

pub async fn client(action: Action) -> Result<()> {
    let wait = matches!(action, Action::Solve { .. });
    let mut result = match action {
        Action::Submit { path } | Action::Solve { path } => {
            let (file, bytes) = report::open(&path).await?;
            ensure!(bytes <= LIMIT, "oversized request");
            let digest = ArtifactId::of(&tokio::fs::read(path).await?);
            call(Op::Submit { bytes, digest }, Some((file, bytes))).await?
        }
        Action::List { offset } => call(Op::List { offset }, None).await?,
        Action::Result { task, full: false } => call(Op::Result { task }, None).await?,
        Action::Result { task, full: true } => {
            println!("{}", read(task, Part::Response).await?);
            return Ok(());
        }
        Action::Model { task, .. } => {
            println!("{}", read(task, Part::Model).await?);
            return Ok(());
        }
        Action::Fact { id } => {
            println!("{}", read(id, Part::Fact).await?);
            return Ok(());
        }
    };
    if wait {
        let task = result["task_id"]
            .as_str()
            .context("missing task ID")?
            .to_owned();
        let hit = result["cache_hit"].clone();
        let mut delay = 25;
        while result["status"] == "running" {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            delay = (delay * 2).min(150);
            result = call(Op::Result { task: task.clone() }, None).await?;
        }
        ensure!(
            result["status"] != "failed",
            "solver failed: {}",
            result["detail"]
        );
        // Preserve binary64 values and potentially large protobuf responses verbatim.
        println!(
            r#"{{"task_id":"{task}","cache_hit":{hit},"result":{}}}"#,
            read(task.clone(), Part::Response).await?
        );
    } else {
        println!("{result}");
    }
    Ok(())
}

pub fn mode() -> String {
    std::env::var("RIFT_PROOF_MODE").unwrap_or_else(|_| "solver".into())
}
pub fn allowed(config: &SolveConfig) -> Vec<&'static str> {
    ["cp-sat", "highs"]
        .into_iter()
        .filter(|s| {
            mode() == "solver"
                && config
                    .settings
                    .adaptive
                    .backends
                    .allows(s, config.settings.solver.backend)
        })
        .collect()
}

// Use the verified wheels installed by Environment::prepare_python, without
// Python startup hooks, the workspace or any user site on the worker path.
pub fn site(python: &Path) -> Result<PathBuf> {
    let lib = python
        .parent()
        .and_then(Path::parent)
        .context("invalid venv")?
        .join("lib");
    fs::read_dir(lib)?
        .filter_map(Result::ok)
        .map(|e| e.path().join("site-packages"))
        .find(|p| p.is_dir())
        .context("solver site-packages unavailable")
}

#[derive(Default)]
struct Tasks {
    // Failed attempts remain queryable even after the same request is retried.
    latest: BTreeMap<String, String>,
    records: BTreeMap<String, Value>,
}

pub struct Broker {
    root: PathBuf,
    python: PathBuf,
    backends: Vec<&'static str>,
    resources: Arc<Resources>,
    threads: u32,
    clock: Clock,
    cancel: CancellationToken,
    slots: Arc<Semaphore>,
    tasks: Arc<Mutex<Tasks>>,
    workers: Mutex<JoinSet<()>>,
}

impl Broker {
    pub fn new(
        paths: &SessionPaths,
        config: &SolveConfig,
        resources: Arc<Resources>,
        clock: Clock,
        cancel: CancellationToken,
    ) -> Result<Option<Arc<Self>>> {
        if mode() != "solver" {
            return Ok(None);
        }
        let root = paths.root.join("broker");
        fs::create_dir_all(root.join("tasks"))?;
        fs::create_dir_all(root.join("facts"))?;
        fs::write(
            root.join("broker.py"),
            include_bytes!("../../../../proof/broker.py"),
        )?;
        fs::write(
            root.join("facts.py"),
            include_bytes!("../../../../proof/facts.py"),
        )?;
        let threads = config.budget.threads;
        Ok(Some(Arc::new(Self {
            root,
            python: paths.root.join("tools/.venv/bin/python"),
            backends: allowed(config),
            resources,
            threads,
            clock,
            cancel,
            slots: Arc::new(Semaphore::new(threads as usize)),
            tasks: Default::default(),
            workers: Default::default(),
        })))
    }

    pub fn configure_replay(&self, cmd: &mut Command) {
        cmd.env("RIFT_FACT_CACHE", self.root.join("facts"))
            .env("RIFT_BROKER_ALLOWED", self.backends.join(","));
        if let Ok(path) = site(&self.python) {
            cmd.env("RIFT_SOLVER_PYTHON", &self.python)
                .env("RIFT_SOLVER_SITE", path);
        }
    }

    pub async fn shutdown(&self) {
        let mut workers = std::mem::take(&mut *self.workers.lock().unwrap());
        while workers.join_next().await.is_some() {}
    }

    pub async fn handle(&self, op: Op, socket: &mut UnixStream) -> Result<Value> {
        let (bytes, digest) = match op {
            Op::List { offset } => {
                return Ok(
                    json!({"tasks":self.tasks.lock().unwrap().records.keys().skip(offset).take(256).collect::<Vec<_>>()}),
                );
            }
            Op::Result { task } => {
                return self
                    .tasks
                    .lock()
                    .unwrap()
                    .records
                    .get(&task)
                    .cloned()
                    .context("unknown task");
            }
            Op::Read { id, part, offset } => {
                ensure!(
                    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) && offset <= LIMIT,
                    "invalid identifier or offset"
                );
                let path = match part {
                    Part::Model => self.root.join("tasks").join(id).join("request.json"),
                    Part::Response => self.root.join("tasks").join(id).join("response.json"),
                    Part::Fact => self.root.join("facts").join(format!("{id}.json")),
                };
                let mut f = tokio::fs::File::open(path)
                    .await
                    .context("unknown broker snapshot")?;
                f.seek(std::io::SeekFrom::Start(offset)).await?;
                let mut data = vec![];
                f.take(CHUNK).read_to_end(&mut data).await?;
                return Ok(json!({"bytes":data,"offset":offset}));
            }
            Op::Submit { bytes, digest } => (bytes, digest),
        };
        ensure!(bytes > 0 && bytes <= LIMIT, "invalid broker request size");
        let mut data = vec![0; bytes as usize];
        socket.read_exact(&mut data).await?;
        ensure!(ArtifactId::of(&data) == digest, "wrong task digest");
        // Leave large numerical arrays in their original representation.
        #[derive(serde::Deserialize)]
        struct Header {
            backend: String,
            #[serde(default)]
            workers: u32,
        }
        let Header { backend, workers } = serde_json::from_slice(&data)?;
        ensure!(
            self.backends.contains(&backend.as_str()),
            "backend not allowed"
        );
        let count = if workers == 0 {
            self.threads
        } else {
            workers.min(self.threads)
        };
        let key = digest.to_string();
        let mut id = key.clone();
        let mut tasks = self.tasks.lock().unwrap();
        ensure!(
            !self.cancel.is_cancelled() && !self.clock.expired(),
            "solve ended"
        );
        if let Some(old) = tasks.latest.get(&key).and_then(|id| tasks.records.get(id)) {
            if old["status"] == "running" || old["status"] == "resolved" {
                let mut result = old.clone();
                result["cache_hit"] = json!(true);
                return Ok(result);
            }
            // Keep the original snapshot addressable after a retry.
            id = ArtifactId::of(uuid::Uuid::new_v4().as_bytes()).to_string();
        }
        let dir = self.root.join("tasks").join(&id);
        let mut cmd = Command::new(&self.python);
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("OPENBLAS_NUM_THREADS", "1")
            .args(["-I", "-S", "-B"])
            .arg(self.root.join("broker.py"))
            .arg("task")
            .arg(site(&self.python)?)
            .arg(count.to_string())
            .current_dir(&dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        fs::create_dir(&dir)?;
        fs::write(dir.join("request.json"), data)?;
        let reply = json!({"task_id":id,"backend":backend,"status":"running","cache_hit":false,"workers":count});
        tasks.latest.insert(key, id.clone());
        tasks.records.insert(id.clone(), reply.clone());
        let records = self.tasks.clone();
        let resources = self.resources.clone();
        let slots = self.slots.clone();
        let clock = self.clock;
        let cancel = self.cancel.clone();
        let mut workers = self.workers.lock().unwrap();
        ensure!(!self.cancel.is_cancelled(), "solve ended");
        while workers.try_join_next().is_some() {}
        workers.spawn(async move {
            let run = async {
                let _permit = tokio::select! {
                    result = slots.acquire_many(count) => result?,
                    _ = cancel.cancelled() => anyhow::bail!("session ended"),
                };
                ensure!(!cancel.is_cancelled() && !clock.expired(), "solve ended");
                let mut process = resources.spawn(cmd, Role::Adaptive)?;
                let status = tokio::select! {
                    status = process.wait() => status?,
                    _ = cancel.cancelled() => { process.terminate().await?; anyhow::bail!("session ended") },
                    _ = tokio::time::sleep(clock.remaining()) => { process.terminate().await?; anyhow::bail!("deadline reached") },
                };
                ensure!(status.success(), "worker exited with {status}");
                Ok::<Value, anyhow::Error>(serde_json::from_slice(&fs::read(
                    dir.join("public.json"),
                )?)?)
            };
            let outcome = run.await;
            let mut result =
                outcome.unwrap_or_else(|e| json!({"status":"failed","detail":e.to_string()}));
            result["task_id"] = json!(id);
            result["workers"] = json!(count);
            records.lock().unwrap().records.insert(id, result);
        });
        Ok(reply)
    }
}
