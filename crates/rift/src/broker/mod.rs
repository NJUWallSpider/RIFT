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
    List,
    Result {
        task: String,
    },
    Model {
        task: String,
        #[arg(long, default_value_t = 0)]
        offset: u64,
    },
}
pub async fn client(action: Action) -> Result<()> {
    let (command, body) = match action {
        Action::Submit { path } => {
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
        Action::Model { task, offset } => (Op::Model { task, offset }, None),
    };
    let result: Value =
        report::exchange(&report::request(ReportOperation::Broker { command })?, body).await?;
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
            Op::Model { task, offset } => {
                ensure!(
                    self.tasks
                        .lock()
                        .unwrap()
                        .get(&task)
                        .is_some_and(|t| proof || t.adaptive),
                    "unknown task"
                );
                use tokio::io::AsyncSeekExt;
                let mut file =
                    tokio::fs::File::open(self.root.join(task).join("request.json")).await?;
                file.seek(std::io::SeekFrom::Start(offset)).await?;
                let mut chunk = vec![];
                file.take(12000).read_to_end(&mut chunk).await?;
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
        let id = digest.to_string();
        let mut tasks = self.tasks.lock().unwrap();
        if let Some(task) = tasks.get_mut(&id) {
            task.adaptive |= !proof;
            return Ok(task.result.clone());
        }
        let dir = self.root.join(&id);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("request.json"), data)?;
        let mut cmd = self.engine.command(&self.engine.python, &dir)?;
        cmd.args(["-I", "-B", "-c", include_str!("worker.py")])
            .arg(serde_json::to_string(&self.engine.settings)?)
            .arg(serde_json::to_string(&self.engine.doctor["solvers"])?)
            .arg(&self.engine.state);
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
            result["workers"] = json!(1);
            records.lock().unwrap().get_mut(&id).unwrap().result = result;
        });
        Ok(reply)
    }
}
