use super::{
    adaptive::{id, render, text_input, token_usage},
    auth::Installation,
    codex::Client,
};
use crate::{
    cli::Format,
    config::SolveConfig,
    runtime::{
        Clock, ObserverSink,
        resources::{Resources, Role},
    },
    session::SessionPaths,
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::state::{EffectiveBounds, LaneStatus, SessionPhase, SolveSnapshot};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::watch,
};
use tokio_util::sync::CancellationToken;

const PROMPT: &str = include_str!("../../../../prompts/observer.md");
const PROFILE: &str = "rift-observer";
const DISABLED_FEATURES: &[&str] = &[
    "shell_tool",
    "apps",
    "plugins",
    "hooks",
    "multi_agent",
    "multi_agent_v2",
    "code_mode",
    "js_repl",
    "memories",
    "shell_snapshot",
];

pub struct Observer {
    pub install: Installation,
    pub paths: SessionPaths,
    pub config: Arc<SolveConfig>,
    pub snapshots: watch::Receiver<SolveSnapshot>,
    pub events: ObserverSink,
    pub clock: Clock,
    pub cancel: CancellationToken,
    pub resources: Arc<Resources>,
    pub terminal: bool,
}

impl Observer {
    pub async fn run(mut self) {
        if let Err(error) = self.observe().await {
            eprintln!("observer: {error:#}");
        }
    }

    async fn observe(&mut self) -> Result<()> {
        let observer = &self.config.settings.observer;
        let delay = Duration::from_secs(observer.start_delay_seconds);
        if delay > self.config.budget.time_limit {
            return Ok(());
        }
        tokio::select! {
            _ = self.cancel.cancelled() => return Ok(()),
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(self.clock.start_time()) + delay) => {}
        }
        if !self.running() {
            return Ok(());
        }
        self.events.started().await?;
        let mut output = tokio::fs::File::create(self.paths.observer.join("reports.jsonl")).await?;
        let language = language(&self.config.settings.ui.language);
        let mut conversation = match tokio::select! {
            _ = self.cancel.cancelled() => return Ok(()),
            startup = self.start() => startup,
        } {
            Ok(conversation) => Some(conversation),
            Err(error) => {
                eprintln!("observer uses deterministic progress summaries: {error:#}");
                None
            }
        };
        let mut baseline_position = 0;
        let mut adaptive_position = 0;
        let mut previous = None::<String>;
        let min = Duration::from_secs(observer.min_interval_seconds);
        let max = Duration::from_secs(observer.max_interval_seconds);
        while self.running() {
            let snapshot = self.snapshots.borrow().clone();
            let signature = Signature::from(&snapshot);
            let context = json!({
                "language": language,
                "snapshot": snapshot,
                "baseline_log_delta": delta(&self.paths.input.join("baseline.log"), &mut baseline_position).await?,
                "adaptive_log_delta": delta(&self.paths.adaptive.join("transcript.jsonl"), &mut adaptive_position).await?,
                "previous_report": previous,
            });
            let generated = if let Some(active) = &mut conversation {
                self.summarize(active, render(PROMPT, &context)).await
            } else {
                Ok(None)
            };
            if !self.running() {
                break;
            }
            let (text, source) = match generated {
                Ok(Some(text)) => (text, "observer"),
                result => {
                    if let Err(error) = result {
                        eprintln!("observer uses deterministic progress summaries: {error:#}");
                        if let Some(active) = conversation.take() {
                            active.stop().await;
                        }
                    }
                    (summary(&snapshot, &language), "controller_summary")
                }
            };
            let text: String = text
                .chars()
                .filter(|&ch| ch == '\n' || ch == '\t' || !ch.is_control())
                .collect();
            let mut record = serde_json::to_vec(&json!({
                "elapsed_ms": self.clock.elapsed(), "source": source, "text": text,
            }))?;
            record.push(b'\n');
            output.write_all(&record).await?;
            output.flush().await?;
            if !self.terminal && self.config.format == Format::Text {
                eprintln!("{text}");
            }
            self.events.report(text.clone(), source).await?;
            previous = Some(text);
            if !self.wait_for_progress(signature, min, max).await? {
                break;
            }
        }
        if let Some(active) = conversation {
            active.stop().await;
        }
        Ok(())
    }

    fn running(&self) -> bool {
        !self.cancel.is_cancelled()
            && !self.clock.expired()
            && self.snapshots.borrow().phase == SessionPhase::Running
    }

    async fn wait_for_progress(
        &mut self,
        previous: Signature,
        min: Duration,
        max: Duration,
    ) -> Result<bool> {
        let started = Instant::now();
        let min = tokio::time::sleep(min);
        let max = tokio::time::sleep(max);
        tokio::pin!(min, max);
        let mut min_elapsed = false;
        loop {
            if !self.running() {
                return Ok(false);
            }
            if min_elapsed && Signature::from(&*self.snapshots.borrow()) != previous {
                return Ok(true);
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return Ok(false),
                _ = &mut max => return Ok(true),
                _ = &mut min, if !min_elapsed => {
                    min_elapsed = true;
                    if log_modified(&self.paths.adaptive.join("transcript.jsonl"), started) {
                        return Ok(true);
                    }
                }
                changed = self.snapshots.changed() => changed?,
            }
        }
    }

    async fn start(&self) -> Result<Conversation> {
        let cwd = self.paths.observer.join("work");
        tokio::fs::create_dir(&cwd).await?;
        let home = serde_json::to_string(&self.install.home)?;
        let root = serde_json::to_string(&self.paths.root)?;
        let cwd_json = serde_json::to_string(&cwd)?;
        let mut command = self.install.command();
        for config in [
            format!("default_permissions={PROFILE:?}"),
            format!(
                "permissions.{PROFILE}={{filesystem={{\":minimal\"=\"read\",{home}=\"deny\",{root}=\"deny\",{cwd_json}=\"read\",\"/tmp\"=\"deny\",\"/private/tmp\"=\"deny\"}},network={{enabled=false}}}}",
            ),
            "approval_policy=\"never\"".into(),
            "shell_environment_policy={inherit=\"none\"}".into(),
            "allow_login_shell=false".into(),
            "project_doc_max_bytes=0".into(),
            "web_search=\"disabled\"".into(),
            "mcp_servers={}".into(),
        ] {
            command.arg("-c").arg(config);
        }
        for feature in DISABLED_FEATURES {
            command.arg("-c").arg(format!("features.{feature}=false"));
        }
        command.arg("app-server").current_dir(&cwd);
        let client = Client::start(
            command,
            &self.paths.observer.join("transcript.jsonl"),
            &self.paths.observer.join("stderr.log"),
            &self.resources,
            Role::Observer,
        )
        .await?;
        client.initialize().await?;
        let model = match &self.config.settings.observer.model {
            Some(model) => Some(model.clone()),
            None => preferred_model(client.request("model/list", json!({"limit":100})).await?),
        };
        let thread = client
            .request(
                "thread/start",
                json!({
                    "cwd":cwd, "permissions":PROFILE, "approvalPolicy":"never",
                    "model":model, "ephemeral":true, "dynamicTools":[], "environments":[],
                }),
            )
            .await?;
        let thread_id = id(&thread, "thread")?.to_owned();
        verify_disabled_tools(&client, &thread_id).await?;
        let used_model = thread["model"]
            .as_str()
            .context("observer model missing from thread response")?;
        self.events.model(used_model.into()).await?;
        Ok(Conversation {
            client,
            thread: thread_id,
            turn: None,
        })
    }

    async fn summarize(&self, active: &mut Conversation, prompt: String) -> Result<Option<String>> {
        let response = tokio::select! {
            _ = self.cancel.cancelled() => return Ok(None),
            response = active.client.request("turn/start", json!({
                "threadId": active.thread, "permissions":PROFILE, "input":text_input(prompt),
                "environments":[],
                "effort":self.config.settings.observer.effort,
            })) => response?,
        };
        active.turn = Some(id(&response, "turn")?.into());
        let mut text = String::new();
        loop {
            let notification = tokio::select! {
                _ = self.cancel.cancelled() => return Ok(None),
                next = active.client.next() => next?,
            };
            let params = notification.params;
            if params["threadId"]
                .as_str()
                .is_some_and(|thread| thread != active.thread)
            {
                continue;
            }
            match notification.method.as_str() {
                "item/agentMessage/delta" => {
                    if let Some(delta) = params["delta"].as_str()
                        && text.len() < 6_000
                    {
                        text.extend(delta.chars().take(6_000 - text.len()));
                    }
                }
                "item/completed" if params["item"]["type"] == "agentMessage" => {
                    if let Some(full) = params["item"]["text"].as_str() {
                        text = full.chars().take(4_000).collect();
                    }
                }
                "thread/tokenUsage/updated" => self.events.tokens(token_usage(&params)?).await?,
                "turn/completed" if params["turn"]["id"].as_str() == active.turn.as_deref() => {
                    active.turn = None;
                    ensure!(
                        params["turn"]["status"] == "completed",
                        "observer turn did not complete"
                    );
                    let text = text.trim();
                    return Ok((!text.is_empty()).then(|| text.into()));
                }
                _ => {}
            }
        }
    }
}

struct Conversation {
    client: Client,
    thread: String,
    turn: Option<String>,
}

impl Conversation {
    async fn stop(self) {
        if let Some(turn) = &self.turn {
            let _ = tokio::time::timeout(
                Duration::from_millis(275),
                self.client.interrupt(&self.thread, turn),
            )
            .await;
        }
        let _ = self.client.stop().await;
    }
}

#[derive(PartialEq)]
struct Signature {
    bounds: EffectiveBounds,
    baseline: LaneStatus,
    adaptive: LaneStatus,
}

impl From<&SolveSnapshot> for Signature {
    fn from(state: &SolveSnapshot) -> Self {
        Self {
            bounds: state.effective,
            baseline: state.baseline.status,
            adaptive: state.adaptive.status,
        }
    }
}

fn preferred_model(models: Value) -> Option<String> {
    let models = models["data"].as_array()?;
    models
        .iter()
        .filter_map(|entry| {
            let name = entry["model"].as_str()?;
            let tier = if name.contains("nano") {
                0
            } else if name.contains("mini") {
                1
            } else if entry["isDefault"] == true {
                2
            } else {
                3
            };
            Some((tier, name))
        })
        .min()
        .map(|(_, name)| name.to_owned())
}

async fn verify_disabled_tools(client: &Client, thread: &str) -> Result<()> {
    let mut cursor = None::<String>;
    let mut disabled = std::collections::BTreeSet::new();
    loop {
        let response = client
            .request(
                "experimentalFeature/list",
                json!({"threadId":thread,"limit":100,"cursor":cursor}),
            )
            .await?;
        for flag in response["data"]
            .as_array()
            .context("observer feature list missing")?
        {
            if flag["enabled"] == false
                && let Some(name) = flag["name"].as_str()
            {
                disabled.insert(name.to_owned());
            }
        }
        cursor = response["nextCursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    // In the pinned version UnifiedExec is a shell backend. Empty environments
    // remove its entire tool family, including filesystem tools such as apply_patch.
    for &required in DISABLED_FEATURES {
        if !disabled.contains(required) {
            bail!("could not confirm observer feature {required} was disabled");
        }
    }
    Ok(())
}

async fn delta(path: &Path, position: &mut u64) -> Result<String> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.into()),
    };
    let end = file.metadata().await?.len();
    let start = (*position).min(end).max(end.saturating_sub(8_192));
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut buffer = Vec::new();
    file.take(end - start).read_to_end(&mut buffer).await?;
    *position = end;
    Ok(String::from_utf8_lossy(&buffer).into_owned())
}

fn log_modified(path: &Path, since: Instant) -> bool {
    let now = std::time::SystemTime::now();
    path.metadata()
        .and_then(|entry| entry.modified())
        .ok()
        .and_then(|stamp| now.duration_since(stamp).ok())
        .is_some_and(|age| age <= since.elapsed())
}

fn language(config: &str) -> String {
    if config != "auto" {
        return config.to_owned();
    }
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok())
        .unwrap_or_default();
    if locale.starts_with("zh") {
        "Chinese".into()
    } else {
        "English".into()
    }
}

fn summary(snapshot: &SolveSnapshot, language: &str) -> String {
    let primal = snapshot
        .effective
        .primal
        .map_or("—".into(), |p| p.bound.value.get().to_string());
    let dual = snapshot
        .effective
        .dual
        .map_or("—".into(), |d| d.value.get().to_string());
    let seconds = snapshot.elapsed_ms / 1_000;
    if matches!(language, "Chinese" | "zh" | "zh-CN") {
        format!("已用时 {seconds} 秒。已核验可行解目标 {primal}，对偶界 {dual}。")
    } else {
        format!("{seconds} s elapsed. Verified primal {primal}. Effective dual {dual}.")
    }
}

pub fn freeze_prompt(paths: &SessionPaths) -> Result<String> {
    std::fs::write(paths.observer.join("prompt.md"), PROMPT)?;
    Ok(blake3::hash(PROMPT.as_bytes()).to_hex().to_string())
}
