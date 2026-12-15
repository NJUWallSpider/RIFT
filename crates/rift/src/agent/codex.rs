use crate::runtime::{
    process::ManagedProcess,
    resources::{Resources, Role},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter},
    process::{ChildStdin, Command},
    sync::{Mutex as AsyncMutex, mpsc, oneshot},
    task::JoinHandle,
};

const MAX_FRAME: usize = 16 * 1024 * 1024;
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Client {
    process: ManagedProcess,
    io: Arc<Router>,
    notifications: mpsc::Receiver<Notification>,
    read: JoinHandle<Result<()>>,
    stderr: JoinHandle<std::io::Result<u64>>,
}

#[derive(Debug, Deserialize)]
pub struct Notification {
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

type Pending = HashMap<u64, oneshot::Sender<std::result::Result<Value, RpcError>>>;

struct Router {
    input: AsyncMutex<ChildStdin>,
    pending: Mutex<Pending>,
    sequence: AtomicU64,
}

#[derive(Debug, Deserialize, thiserror::Error)]
#[error("Codex RPC {code}: {message}")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Value,
}

impl Client {
    pub async fn start(
        mut command: Command,
        transcript: &Path,
        stderr_path: &Path,
        resources: &Arc<Resources>,
        role: Role,
    ) -> Result<Self> {
        let log = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(transcript)
            .await?;
        let mut stderr_log = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(stderr_path)
            .await?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut process = resources.spawn(command, role)?;
        let stdout = process.child.stdout.take().context("App Server stdout")?;
        let mut stderr = process.child.stderr.take().context("App Server stderr")?;
        let input = process.child.stdin.take().context("App Server stdin")?;
        let io = Arc::new(Router {
            input: AsyncMutex::new(input),
            pending: Mutex::new(HashMap::new()),
            sequence: AtomicU64::new(1),
        });
        let (notifications, receive) = mpsc::channel(64);
        let read = tokio::spawn(read_app_server(
            BufReader::new(stdout),
            BufWriter::new(log),
            Arc::clone(&io),
            notifications,
        ));
        let stderr =
            tokio::spawn(async move { tokio::io::copy(&mut stderr, &mut stderr_log).await });
        Ok(Self {
            process,
            io,
            notifications: receive,
            read,
            stderr,
        })
    }

    pub async fn initialize(&self) -> Result<()> {
        self.request(
            "initialize",
            json!({
                "clientInfo": {"name":"rift", "title":"RIFT", "version":env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": true},
            }),
        )
        .await?;
        self.io.send(json!({"method":"initialized"})).await
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_with_timeout(method, params, REQUEST_TIMEOUT)
            .await
    }

    pub(crate) async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        Self::send_request(&self.io, method, params, timeout).await
    }

    /// The read loop must keep draining notifications during a long tool call.
    pub(super) fn steer(
        &self,
        params: Value,
    ) -> impl Future<Output = Result<Value>> + Send + 'static {
        let io = self.io.clone();
        async move { Self::send_request(&io, "turn/steer", params, REQUEST_TIMEOUT).await }
    }

    async fn send_request(
        io: &Arc<Router>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let id = io.sequence.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = oneshot::channel();
        io.pending.lock().expect("request router").insert(id, send);
        let _pending = PendingRequest { router: io, id };
        tokio::time::timeout(timeout, async {
            io.send(json!({"id": id, "method": method, "params": params}))
                .await?;
            receive
                .await
                .context("Codex App Server disconnected")?
                .map_err(anyhow::Error::from)
        })
        .await
        .with_context(|| format!("Codex {method} timed out"))?
    }

    pub async fn next(&mut self) -> Result<Notification> {
        self.notifications
            .recv()
            .await
            .context("Codex App Server closed its notifications")
    }

    pub fn try_next(&mut self) -> Option<Notification> {
        self.notifications.try_recv().ok()
    }

    pub async fn interrupt(&self, thread: &str, turn: &str) -> Result<()> {
        self.request(
            "turn/interrupt",
            json!({"threadId": thread, "turnId": turn}),
        )
        .await?;
        Ok(())
    }

    pub async fn stop(mut self) -> Result<()> {
        // Drain the notification sender while terminating so the reader can flush its log.
        self.notifications.close();
        let status = self.process.terminate().await;
        let read = self.read.await?;
        if let Err(error) = read {
            eprintln!("Codex transcript: {error:#}");
        }
        self.stderr.await??;
        status?;
        Ok(())
    }
}

impl Router {
    async fn send(&self, message: Value) -> Result<()> {
        let mut frame = serde_json::to_vec(&message)?;
        ensure!(frame.len() < MAX_FRAME, "Codex request frame is too large");
        frame.push(b'\n');
        let mut writer = self.input.lock().await;
        writer.write_all(&frame).await?;
        writer.flush().await?;
        Ok(())
    }
}

struct PendingRequest<'a> {
    router: &'a Router,
    id: u64,
}

impl Drop for PendingRequest<'_> {
    fn drop(&mut self) {
        self.router
            .pending
            .lock()
            .expect("request router")
            .remove(&self.id);
    }
}

async fn read_app_server(
    mut stdout: impl AsyncBufRead + Unpin,
    mut transcript: BufWriter<tokio::fs::File>,
    router: Arc<Router>,
    notifications: mpsc::Sender<Notification>,
) -> Result<()> {
    let result = async {
        let mut frame = Vec::new();
        while read_line(&mut stdout, &mut frame).await? {
            let message: Value =
                serde_json::from_slice(&frame).context("decode Codex App Server frame")?;
            if let Some(id) = message.get("id") {
                if message.get("method").is_some() {
                    // RIFT clients never grant server-initiated privilege requests.
                    router.send(json!({
                        "id": id, "error":{"code": -32601, "message":"Request unavailable in RIFT"}
                    })).await?;
                } else if let Some(id) = id.as_u64()
                    && let Some(sender) = router.pending.lock().expect("request router").remove(&id)
                {
                    let reply = if let Some(error) = message.get("error") {
                        Err(serde_json::from_value::<RpcError>(error.clone())?)
                    } else {
                        Ok(message
                            .get("result")
                            .cloned()
                            .context("Codex response has no result")?)
                    };
                    let _ = sender.send(reply);
                }
                continue;
            }
            let notification: Notification = serde_json::from_value(message)?;
            let method = notification.method.as_str();
            if matches!(
                method,
                "turn/started"
                    | "turn/completed"
                    | "thread/goal/updated"
                    | "item/started"
                    | "item/completed"
                    | "item/agentMessage/delta"
                    | "item/commandExecution/outputDelta"
                    | "thread/tokenUsage/updated"
                    | "error"
            ) {
                transcript.write_all(&frame).await?;
                transcript.flush().await?;
                let final_message = method == "item/completed"
                    && notification.params["item"]["type"] == "agentMessage";
                if final_message
                    || matches!(
                        method,
                        "turn/started" | "turn/completed" | "error" | "thread/tokenUsage/updated"
                    )
                {
                    let _ = notifications.send(notification).await;
                } else {
                    let _ = notifications.try_send(notification);
                }
            }
        }
        Ok(())
    }
    .await;
    router.pending.lock().expect("request router").clear();
    transcript.flush().await?;
    result
}

async fn read_line(stream: &mut (impl AsyncBufRead + Unpin), frame: &mut Vec<u8>) -> Result<bool> {
    frame.clear();
    loop {
        let buf = stream.fill_buf().await?;
        if buf.is_empty() {
            if frame.is_empty() {
                return Ok(false);
            }
            bail!("Codex App Server sent a partial frame");
        }
        let newline = buf.iter().position(|&byte| byte == b'\n');
        let len = newline.map_or(buf.len(), |index| index + 1);
        ensure!(
            frame.len() + len <= MAX_FRAME,
            "Codex response frame is too large"
        );
        frame.extend_from_slice(&buf[..len]);
        stream.consume(len);
        if newline.is_some() {
            return Ok(true);
        }
    }
}
