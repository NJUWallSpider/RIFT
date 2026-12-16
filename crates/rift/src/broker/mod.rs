//! Content addressing joins identical subscribers. Only VERIFT authenticates
//! facts and determines whether a different mathematical request can reuse one.
use crate::{
    config::SolveConfig,
    report,
    verification::{Engine, read},
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    ArtifactId,
    protocol::{BrokerCommand as Op, ReportOperation},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{io::AsyncReadExt, net::UnixStream, task::JoinSet};

#[derive(clap::Subcommand)]
pub enum Action {
    Submit {
        path: PathBuf,
    },
    /// Wait for a native CP-SAT search and collect its response.
    #[command(hide = true)]
    Solve {
        path: PathBuf,
    },
    List,
    Result {
        task: String,
    },
    Model {
        task: String,
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// Reassemble a complete frozen request across bounded IPC frames.
        #[arg(long, conflicts_with = "offset")]
        full: bool,
    },
}

async fn get(command: Op) -> Result<Value> {
    let v: Value =
        report::exchange(&report::request(ReportOperation::Broker { command })?, None).await?;
    ensure!(v.get("error").is_none(), "broker rejected request");
    Ok(v)
}

async fn collect_model(task: String) -> Result<Value> {
    let mut bytes = Vec::new();
    loop {
        let offset = bytes.len() as u64;
        let reply = get(Op::Model {
            task: task.clone(),
            offset,
        })
        .await?;
        ensure!(reply["offset"] == offset, "wrong model offset");
        let piece: Vec<u8> = serde_json::from_value(reply["bytes"].clone())?;
        ensure!(bytes.len() + piece.len() <= 64 << 20, "oversized model");
        bytes.extend(&piece);
        if piece.len() < MODEL_CHUNK {
            return Ok(serde_json::from_slice(&bytes)?);
        }
    }
}

async fn collect_response(mut result: Value) -> Result<Value> {
    let task = result["task_id"]
        .as_str()
        .context("broker rejected search")?
        .to_owned();
    let mut delay = 25;
    while result["status"] == "running" {
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        delay = (delay * 2).min(150);
        result = get(Op::Result { task: task.clone() }).await?;
    }
    if let Some(length) = result["response_bytes"].as_u64() {
        ensure!(
            length <= 64 << 20 && length % 2 == 0,
            "invalid CP-SAT response length"
        );
        let mut response = String::with_capacity(length as usize);
        while response.len() < length as usize {
            let offset = response.len() as u64;
            let reply = get(Op::Response {
                task: task.clone(),
                offset,
            })
            .await?;
            let piece = reply["hex"].as_str().context("missing search response")?;
            ensure!(
                reply["offset"] == offset
                    && !piece.is_empty()
                    && offset + piece.len() as u64 <= length,
                "invalid response chunk"
            );
            response.push_str(piece);
        }
        result["response_hex"] = json!(response);
    }
    Ok(result)
}

const MODEL_CHUNK: usize = 12_000;
pub async fn client(action: Action) -> Result<()> {
    let wait = matches!(action, Action::Solve { .. });
    let (command, body) = match action {
        Action::Submit { path } | Action::Solve { path } => {
            let bytes = tokio::fs::read(&path).await?;
            let (file, n) = report::open(&path).await?;
            (
                Op::Submit {
                    bytes: n,
                    digest: ArtifactId::of(&bytes),
                },
                Some((file, n)),
            )
        }
        Action::Result { task } => (Op::Result { task }, None),
        Action::List => (Op::List, None),
        Action::Model {
            task, full: true, ..
        } => {
            println!("{}", collect_model(task).await?);
            return Ok(());
        }
        Action::Model { task, offset, .. } => (Op::Model { task, offset }, None),
    };
    let result: Value =
        report::exchange(&report::request(ReportOperation::Broker { command })?, body).await?;
    let result = if wait {
        collect_response(result).await?
    } else {
        result
    };
    println!("{result}");
    ensure!(result.get("error").is_none(), "broker rejected request");
    Ok(())
}
struct Task {
    adaptive: bool,
    result: Value,
}
pub struct Broker {
    engine: Engine,
    root: PathBuf,
    cp: bool,
    highs: bool,
    tasks: Arc<Mutex<BTreeMap<String, Task>>>,
    workers: Mutex<JoinSet<()>>,
}
impl Broker {
    pub fn new(engine: Engine, root: PathBuf, config: &SolveConfig) -> Self {
        let allowed = |s| {
            config
                .settings
                .adaptive
                .backends
                .allows(s, config.settings.solver.backend)
        };
        Self {
            engine,
            root,
            cp: allowed("cp-sat"),
            highs: allowed("highs"),
            tasks: Default::default(),
            workers: Default::default(),
        }
    }
    /// Complete and authenticate the body before taking the channel's
    /// admission lock. A stalled upload cannot delay finish or slip past it.
    pub async fn receive(command: &Op, socket: &mut UnixStream) -> Result<Option<Vec<u8>>> {
        let Op::Submit { bytes, digest } = command else {
            return Ok(None);
        };
        ensure!(*bytes > 0 && *bytes <= 64 << 20, "invalid task size");
        let mut data = vec![0; *bytes as usize];
        socket.read_exact(&mut data).await?;
        ensure!(ArtifactId::of(&data) == *digest, "wrong task digest");
        Ok(Some(data))
    }

    pub async fn handle(&self, proof: bool, command: Op, body: Option<Vec<u8>>) -> Result<Value> {
        let response = matches!(command, Op::Response { .. });
        let digest = match command {
            Op::Submit { digest, .. } => digest,
            Op::List => {
                let tasks = self.tasks.lock().unwrap();
                return Ok(
                    json!({"tasks":tasks.iter().filter(|(_,t)|proof||t.adaptive).take(256).map(|(k,_)|k).collect::<Vec<_>>()}),
                );
            }
            Op::Result { task } => {
                let tasks = self.tasks.lock().unwrap();
                return Ok(tasks
                    .get(&task)
                    .filter(|t| proof || t.adaptive)
                    .context("unknown task")?
                    .result
                    .clone());
            }
            Op::Model { task, offset } | Op::Response { task, offset } => {
                ensure!(
                    self.tasks
                        .lock()
                        .unwrap()
                        .get(&task)
                        .is_some_and(|t| (proof || t.adaptive)
                            && (!response || t.result["response_bytes"].is_u64())),
                    "unknown task"
                );
                use tokio::io::AsyncSeekExt;
                let filename = if response {
                    "response.hex"
                } else {
                    "request.json"
                };
                let mut file = tokio::fs::File::open(self.root.join(task).join(filename)).await?;
                file.seek(std::io::SeekFrom::Start(offset)).await?;
                let mut chunk = vec![];
                if response {
                    file.take(48_000).read_to_end(&mut chunk).await?;
                    return Ok(json!({"hex":String::from_utf8(chunk)?,"offset":offset}));
                }
                file.take(MODEL_CHUNK as u64)
                    .read_to_end(&mut chunk)
                    .await?;
                return Ok(json!({"bytes":chunk,"offset":offset}));
            }
        };
        let data = body.context("missing broker request")?;
        let request: Value = serde_json::from_slice(&data)?;
        let backend = request["backend"].as_str().context("missing backend")?;
        match backend {
            "cp-sat" if self.cp && self.engine.settings.cp_sat => {}
            "highs-lp-exact" if self.highs => {}
            "highs-mip" if self.highs && self.engine.settings.highs_numeric => {}
            _ => bail!("backend unavailable"),
        }
        let mut id = digest.to_string();
        let mut tasks = self.tasks.lock().unwrap();
        if let Some(task) = tasks.get_mut(&id) {
            // Joining a live native search is safe. Never replay a timed-out
            // observation or bypass reuse=off for an independent search.
            if task.result["status"] == "running"
                || (self.engine.settings.reuse != "off"
                    && (request["format"] != "rift-cp-search-v1"
                        || task.result["status"] == "resolved"))
            {
                task.adaptive |= !proof;
                return Ok(task.result.clone());
            }
            id = ArtifactId::of(format!("{id}:{}", uuid::Uuid::new_v4()).as_bytes()).to_string();
        }
        let dir = self.root.join(&id);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("request.json"), data)?;
        let mut cmd = self.engine.command(&self.engine.python, &dir)?;
        cmd.args(["-I", "-B", "-c", include_str!("worker.py")])
            .arg(serde_json::to_string(&self.engine.settings)?)
            .arg(serde_json::to_string(&self.engine.doctor["solvers"])?)
            .arg(&self.engine.state)
            .arg(self.engine.resources.threads.to_string());
        let reply = json!({"task_id":id,"backend":backend,"workers":1,"status":"running"});
        tasks.insert(
            id.clone(),
            Task {
                result: reply.clone(),
                adaptive: !proof,
            },
        );
        let records = self.tasks.clone();
        let engine = self.engine.clone();
        let mut workers = self.workers.lock().unwrap();
        while workers.try_join_next().is_some() {}
        workers.spawn(async move {
            let outcome = engine
                .execute(cmd, &dir, "solver")
                .await
                .and_then(|()| read(&dir.join("public.json")));
            let mut result = outcome.unwrap_or_else(|_| json!({"status":"unsupported_or_failed"}));
            result["task_id"] = json!(id);
            if result["workers"].is_null() {
                result["workers"] = json!(1);
            }
            records.lock().unwrap().get_mut(&id).unwrap().result = result;
        });
        Ok(reply)
    }
}
