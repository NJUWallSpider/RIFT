//! The managed client renews a short lease while waiting for a verdict.
//! Only the host's frozen snapshot and the private receipt can certify a claim.
use super::Engine;
use crate::runtime::{EventSink, process::GRACE};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{oneshot, watch},
};

pub struct Control {
    id: String,
    start: Instant,
    sink: EventSink,
    state: Mutex<State>,
    pause: watch::Sender<bool>,
    exit: Mutex<Option<oneshot::Receiver<()>>>,
    cancel: tokio_util::sync::CancellationToken,
}
struct State {
    last_poll: Instant,
    stage: String,
    paused: bool,
    last_update: Instant,
}

impl Control {
    pub fn new(id: &str, sink: EventSink) -> Self {
        let start = Instant::now();
        Self {
            id: id.into(),
            start,
            sink,
            state: Mutex::new(State {
                last_poll: start,
                stage: "queued".into(),
                paused: false,
                last_update: start,
            }),
            pause: watch::channel(false).0,
            cancel: Default::default(),
            exit: Mutex::default(),
        }
    }
    pub fn snapshot(&self, poll: bool) -> Value {
        let mut state = self.state.lock().unwrap();
        if poll {
            state.last_poll = Instant::now()
        }
        json!({"attempt_id":self.id,"operation":"verify","status":"verifying","stage":state.stage,"paused":state.paused,
            "elapsed_ms":self.start.elapsed().as_millis()})
    }
    pub fn switch(&self, pause: bool) {
        self.pause.send_replace(pause);
    }
    pub fn cancel(&self) {
        self.cancel.cancel()
    }
    pub async fn wait_for_exit(&self) {
        let exit = self.exit.lock().unwrap().take();
        if let Some(exit) = exit {
            let _ = tokio::time::timeout(GRACE, exit).await;
        }
    }
    pub async fn cancelled(&self) {
        loop {
            tokio::select! {
                _=self.cancel.cancelled()=>return,
                _=tokio::time::sleep(Duration::from_secs(1))=>{
                    let state=self.state.lock().unwrap();
                    if state.last_poll.elapsed() > Duration::from_secs(5){return}
                    if state.last_update.elapsed() >= Duration::from_secs(15){
                        drop(state);
                        self.progress("");
                    }
                }
            }
        }
    }
    pub fn progress(&self, stage: &str) {
        let mut state = self.state.lock().unwrap();
        match stage {
            "paused" => state.paused = true,
            "resumed" => state.paused = false,
            "pinning" | "challenge" | "solution" | "kernel" | "native_compile" | "native_run"
            | "solving" | "proving" | "finalizing" => state.stage = stage.into(),
            "" => {}
            _ => return,
        }
        state.last_update = Instant::now();
        self.sink.proof_updates.verification(
            self.sink.clock.elapsed(),
            &self.id,
            if state.paused { "paused" } else { &state.stage },
            self.start.elapsed().as_millis() as u64,
        );
    }
}

impl Engine {
    // Closing the only writer lets the supervisor kill its nested group, even
    // on task abort. Never kill the supervisor before it can reap that group.
    pub(super) async fn controlled(
        &self,
        mut cmd: Command,
        err: &Path,
        control: Option<&Control>,
    ) -> Result<std::process::ExitStatus> {
        let mut log = std::fs::File::create_new(err)?;
        cmd.env("VERIFT_RIFT_CONTROL", "1")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped());
        let mut proc = self.resources.spawn_supervisor(cmd)?;
        let mut pipe = proc.stdin.take().context("VERIFT control pipe")?;
        let mut lines = BufReader::new(proc.stderr.take().context("VERIFT events")?).lines();
        // If this future is dropped, the background reaper still waits.
        let notify = control.map(|c| {
            let (tx, rx) = oneshot::channel();
            *c.exit.lock().unwrap() = Some(rx);
            tx
        });
        let wait = tokio::spawn(async move {
            let status = proc.wait().await;
            if let Some(tx) = notify {
                let _ = tx.send(());
            }
            status
        });
        let mut paused = false;
        let mut commands = control.map(|c| c.pause.subscribe());
        if let Some(tx) = commands.as_mut() {
            tx.mark_changed();
        }
        loop {
            tokio::select! {
                row=lines.next_line()=>{
                    let Some(row)=row? else {break};
                    ensure!(row.len()<65536,"oversized worker diagnostic");
                    writeln!(log,"{row}")?;
                    if let (Some(c),Some(stage))=(control,row.strip_prefix("stage ")){c.progress(stage)}
                }
                _=async{commands.as_mut().unwrap().changed().await}, if commands.is_some()=>{
                    let next=*commands.as_mut().unwrap().borrow_and_update();
                    if paused!=next {
                        paused=next;
                        let _=pipe.write_all(if paused {b"P"} else {b"R"}).await;
                    }
                }
            }
        }
        Ok(wait.await??)
    }
}
