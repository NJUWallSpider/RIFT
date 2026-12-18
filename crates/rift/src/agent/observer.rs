use super::{
    adaptive::{id, render_json, text_input, token_usage},
    auth::Installation,
    codex::Client,
    environment::{inline, string},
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
use rift_core::{
    event::{ExpansionCheck, ExpansionStatus},
    state::{AgentFinishes, EffectiveBounds, LaneStatus, SessionPhase, SolveSnapshot},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, process::Command, sync::watch};
use tokio_util::sync::CancellationToken;

const PROMPT_EN: &str = include_str!("../../../../prompts/observer.en.md");
const UPDATE_EN: &str = include_str!("../../../../prompts/observer-update.en.md");
const PROMPT_ZH: &str = include_str!("../../../../prompts/observer.zh.md");
const UPDATE_ZH: &str = include_str!("../../../../prompts/observer-update.zh.md");

/// Observer system and per-turn prompts written in the report language.
fn prompts(language: &str) -> (&'static str, &'static str) {
    if is_chinese(language) {
        (PROMPT_ZH, UPDATE_ZH)
    } else {
        (PROMPT_EN, UPDATE_EN)
    }
}

pub(crate) fn is_chinese(language: &str) -> bool {
    let language = language.to_lowercase();
    language.starts_with("zh") || language.starts_with("chinese") || language.contains("中文")
}
const PROFILE: &str = "rift-observer";
const LOG_BYTES: u32 = 4096;
const DISABLED_FEATURES: &[&str] = &[
    "apps",
    "plugins",
    "goals",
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
        let (system_prompt, update_template) = prompts(&language);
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
        let mut previous_snapshot = None::<SolveSnapshot>;
        let mut turn_index = 0_u64;
        let mut trigger = "initial";
        let min = Duration::from_secs(observer.min_interval_seconds);
        let max = Duration::from_secs(observer.max_interval_seconds);
        while self.running() {
            let read_at = Instant::now();
            let excerpts = match &conversation {
                Some(active) => tokio::select! {
                    _ = self.cancel.cancelled() => break,
                    excerpts = log_excerpts(&active.client, &self.paths) => excerpts,
                },
                None => Value::Null,
            };
            if !self.running() {
                break;
            }
            let snapshot = self.snapshots.borrow().clone();
            let signature = Signature::from(&snapshot);
            let context = json!({
                "language": language,
                "trigger": trigger,
                "readable_paths": {
                    "status": self.paths.status(),
                    "events": self.paths.root.join("events.jsonl"),
                    "manifest": self.paths.root.join("manifest.json"),
                    "baseline_log": self.paths.input.join("baseline.log"),
                    "adaptive_workspace": self.paths.workspace,
                    "adaptive_transcript": self.paths.adaptive.join("transcript.jsonl"),
                    "proof_workspace": self.paths.proof.join("workspace"),
                    "proof_transcript": self.paths.proof.join("transcript.jsonl"),
                },
                "log_excerpts": excerpts,
                "snapshot": snapshot,
                "notable_events": notable_events(previous_snapshot.as_ref(), &snapshot),
            });
            let update_prompt = render_json(update_template, "{{observer_json}}", &context);
            let prompt = if turn_index == 0 {
                format!("{system_prompt}\n\n{update_prompt}")
            } else {
                update_prompt
            };
            turn_index += 1;
            previous_snapshot = Some(snapshot.clone());
            let (text, source) = if let Some(active) = &mut conversation {
                match self.summarize(active, prompt).await {
                    Ok(Some(text)) => Some((text, "observer")),
                    Ok(None) => None,
                    Err(error) => {
                        eprintln!("observer uses deterministic progress summaries: {error:#}");
                        if let Some(active) = conversation.take() {
                            active.stop().await;
                        }
                        Some((summary(&snapshot, &language), "controller_summary"))
                    }
                }
            } else {
                Some((summary(&snapshot, &language), "controller_summary"))
            }
            .unzip();
            if !self.running() {
                break;
            }
            if let (Some(text), Some(source)) = (text, source) {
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
                self.events.report(text, source).await?;
            }
            let Some(next_trigger) = self.wait_for_progress(signature, read_at, min, max).await?
            else {
                break;
            };
            trigger = next_trigger;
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
        read_at: Instant,
        min: Duration,
        max: Duration,
    ) -> Result<Option<&'static str>> {
        // Transcripts can advance between controller events, including during a report.
        let mut logs =
            tokio::time::interval_at(tokio::time::Instant::now() + min, Duration::from_secs(1));
        let max = tokio::time::sleep(max);
        tokio::pin!(max);
        let mut min_elapsed = false;
        loop {
            if !self.running() {
                return Ok(None);
            }
            if min_elapsed && Signature::from(&*self.snapshots.borrow()) != previous {
                return Ok(Some("progress"));
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return Ok(None),
                _ = &mut max => return Ok(Some("heartbeat")),
                _ = logs.tick() => {
                    min_elapsed = true;
                    if log_modified(&self.paths.adaptive.join("transcript.jsonl"), read_at)
                        || log_modified(&self.paths.proof.join("transcript.jsonl"), read_at)
                        || log_modified(&self.paths.input.join("baseline.log"), read_at)
                    {
                        return Ok(Some("progress"));
                    }
                }
                changed = self.snapshots.changed() => changed?,
            }
        }
    }

    async fn start(&self) -> Result<Conversation> {
        let cwd = self.paths.observer.join("work");
        tokio::fs::create_dir_all(&cwd).await?;
        let client = Client::start(
            observer_command(&self.paths, &self.install, &cwd, &self.cancel)?,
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
                    "model":model, "ephemeral":true, "dynamicTools":[],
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
                "item/started" if params["item"]["type"] == "agentMessage" => text.clear(),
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

fn observer_command(
    paths: &SessionPaths,
    install: &Installation,
    cwd: &Path,
    _cancel: &CancellationToken,
) -> Result<Command> {
    let access = filesystem_access(
        paths,
        &install.home,
        #[cfg(target_os = "linux")]
        install.executable(),
        cwd,
        #[cfg(target_os = "linux")]
        _cancel,
    )?;
    let filesystem = inline(&access)?;
    let env = inline(&BTreeMap::from([
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ("PYTHONNOUSERSITE".to_owned(), "1".to_owned()),
    ]))?;
    let mut command = install.command();
    for config in [
        format!("default_permissions={PROFILE:?}"),
        format!("permissions.{PROFILE}={{filesystem={filesystem},network={{enabled=false}}}}"),
        "approval_policy=\"never\"".into(),
        format!("shell_environment_policy={{inherit=\"none\",set={env}}}"),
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
    command.arg("app-server").current_dir(cwd);
    Ok(command)
}

async fn log_excerpts(client: &Client, paths: &SessionPaths) -> Value {
    let cwd = paths.observer.join("work");
    let baseline = paths.input.join("baseline.log");
    let adaptive = paths.adaptive.join("transcript.jsonl");
    let proof = paths.proof.join("transcript.jsonl");
    let (baseline, adaptive, proof) = tokio::join!(
        read_log(client, &cwd, &baseline),
        read_log(client, &cwd, &adaptive),
        read_log(client, &cwd, &proof)
    );
    json!({"baseline_log": baseline, "adaptive_transcript": adaptive, "proof_transcript": proof})
}

async fn read_log(client: &Client, cwd: &Path, path: &Path) -> Value {
    match client
        .request_with_timeout(
            "command/exec",
            json!({
                "command": ["/usr/bin/tail", "-c", LOG_BYTES.to_string(), path],
                "cwd": cwd, "permissionProfile": PROFILE,
                "env": {"PATH": "/usr/bin:/bin"}, "timeoutMs": 3000, "outputBytesCap": LOG_BYTES,
            }),
            Duration::from_secs(5),
        )
        .await
    {
        Ok(result) if result["exitCode"] == 0 => json!({
            "exit_code": 0,
            "text": result["stdout"],
        }),
        Ok(result) => json!({
            "exit_code": result["exitCode"],
            "error": result["stderr"],
        }),
        Err(error) => json!({"error": error.to_string()}),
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
    verifier_started: bool,
    expansion: Option<ExpansionCheck>,
    finishes: AgentFinishes,
}

impl From<&SolveSnapshot> for Signature {
    fn from(state: &SolveSnapshot) -> Self {
        Self {
            bounds: state.effective,
            baseline: state.baseline.status,
            adaptive: state.adaptive.status,
            verifier_started: state.proof_model.is_some(),
            expansion: state.expansion,
            finishes: state.finishes,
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
    for &required in DISABLED_FEATURES {
        if !disabled.contains(required) {
            bail!("could not confirm observer feature {required} was disabled");
        }
    }
    Ok(())
}

fn notable_events(previous: Option<&SolveSnapshot>, current: &SolveSnapshot) -> Vec<String> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    let mut events = Vec::new();
    if current.effective.primal != previous.effective.primal
        && let Some(primal) = current.effective.primal
    {
        events.push(format!(
            "verified_primal:{} ({:?})",
            primal.bound.value.get(),
            primal.bound.source
        ));
    }
    if current.effective.dual != previous.effective.dual
        && let Some(dual) = current.effective.dual
    {
        events.push(format!(
            "effective_dual:{} ({:?}, {:?})",
            dual.value.get(),
            dual.source,
            dual.trust
        ));
    }
    if current.statistics.conflicts > previous.statistics.conflicts {
        events.push(format!(
            "conflicts:{}",
            current.statistics.conflicts - previous.statistics.conflicts
        ));
    }
    if current.baseline.status != previous.baseline.status {
        events.push(format!("baseline_status:{:?}", current.baseline.status));
    }
    if current.adaptive.status != previous.adaptive.status {
        events.push(format!("adaptive_status:{:?}", current.adaptive.status));
    }
    if current.proof_model != previous.proof_model {
        events.push("verifier_started".into());
    }
    if current.expansion != previous.expansion
        && let Some(check) = current.expansion
    {
        events.push(format!(
            "expansion_check:{}:{:?}",
            check.revision, check.status
        ));
    }
    if current.finishes.solve_ms != previous.finishes.solve_ms {
        events.push("solve_finish".into());
    }
    if current.finishes.proof_ms != previous.finishes.proof_ms {
        events.push("proof_finish".into());
    }
    events
}

fn log_modified(path: &Path, since: Instant) -> bool {
    let now = std::time::SystemTime::now();
    path.metadata()
        .and_then(|entry| entry.modified())
        .ok()
        .and_then(|stamp| now.duration_since(stamp).ok())
        .is_some_and(|age| age <= since.elapsed())
}

pub(crate) fn language(config: &str) -> String {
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
    let zh = is_chinese(language);
    let pick = |en, cn| if zh { cn } else { en };
    let mut text = if zh {
        format!("已用时 {seconds} 秒。已核验可行解目标 {primal}，对偶界 {dual}。")
    } else {
        format!("{seconds} s elapsed. Verified primal {primal}. Effective dual {dual}.")
    };
    if let Some(check) = snapshot.expansion {
        let status = match check.status {
            ExpansionStatus::Checking => pick("in progress", "核对中"),
            ExpansionStatus::Passed => pick("matched", "一致"),
            ExpansionStatus::Failed => pick("failed", "未通过"),
        };
        if zh {
            text.push_str(&format!(
                "验证者的 MPS 展开核对 #{} {status}。",
                check.revision
            ));
        } else {
            text.push_str(&format!(
                " Verifier MPS expansion #{} {status}.",
                check.revision
            ));
        }
    }
    text.push_str(if snapshot.finishes.proof_ms.is_some() {
        pick(
            " Verifier reported proof completion.",
            "验证者已发出证明完成信号。",
        )
    } else if snapshot.adaptive.status.has_exited() {
        pick(
            " Verifier stopped without a finish signal.",
            "验证者已停止，未收到证明完成信号。",
        )
    } else if snapshot.proof_model.is_none() {
        pick(" Verifier is starting.", "验证者正在启动。")
    } else {
        pick(
            " Verifier has not yet reported proof completion.",
            "验证者尚未发出证明完成信号。",
        )
    });
    text
}

pub fn freeze_prompt(paths: &SessionPaths, language_setting: &str) -> Result<String> {
    let (prompt, update) = prompts(&language(language_setting));
    let mut hash = blake3::Hasher::new();
    for (file, prompt) in [("observer.md", prompt), ("observer-update.md", update)] {
        hash.update(file.as_bytes());
        hash.update(prompt.as_bytes());
        std::fs::write(paths.observer.join(file), prompt)?;
    }
    Ok(hash.finalize().to_hex().to_string())
}

fn filesystem_access(
    paths: &SessionPaths,
    codex_home: &Path,
    #[cfg(target_os = "linux")] codex_executable: &Path,
    cwd: &Path,
    #[cfg(target_os = "linux")] cancel: &CancellationToken,
) -> Result<BTreeMap<String, &'static str>> {
    let mut access = BTreeMap::new();
    #[cfg(target_os = "macos")]
    {
        access.insert(":minimal".into(), "read");
        for denied in ["/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp"] {
            if Path::new(denied).exists() {
                access.insert(denied.into(), "deny");
            }
        }
        access.insert(string(codex_home)?, "deny");
        access.insert(string(&paths.root)?, "deny");
    }
    for path in [
        cwd,
        paths.input.as_path(),
        paths.baseline.as_path(),
        paths.adaptive.as_path(),
        paths.proof.as_path(),
    ] {
        access.insert(string(path)?, "read");
    }
    for file in ["events.jsonl", "manifest.json", "config.toml"] {
        access.insert(string(&paths.root.join(file))?, "read");
    }
    #[cfg(target_os = "linux")]
    {
        use super::environment::{is_visible, linux, readable_paths};
        access.insert(string(codex_executable)?, "read");
        access.insert(string(&paths.report_mailbox())?, "deny");
        linux::grant_observer_runtime(&mut access, cancel)?;
        let readable = readable_paths(&access);
        anyhow::ensure!(
            !is_visible(codex_home, &readable),
            "Codex credentials must remain outside observer readable paths"
        );
        access.retain(|path, mode| *mode != "deny" || is_visible(Path::new(path), &readable));
    }
    Ok(access)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rift_core::SessionId;

    #[tokio::test]
    #[ignore = "requires the pinned real Codex binary and OS sandbox support"]
    async fn real_observer_reads_session_logs_and_workspace() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let id = SessionId(uuid::Uuid::new_v4());
        let paths = SessionPaths::create(temp.path(), id, false)?;
        let cwd = paths.observer.join("work");
        std::fs::create_dir_all(&cwd)?;
        let baseline = paths.input.join("baseline.log");
        let workspace = paths.workspace.join("progress.txt");
        std::fs::write(&baseline, "Baseline fixture\n")?;
        std::fs::write(
            paths.adaptive.join("transcript.jsonl"),
            "Adaptive fixture\n",
        )?;
        std::fs::write(paths.proof.join("transcript.jsonl"), "Verifier fixture\n")?;
        let proof_file = paths.proof.join("workspace/Expand.lean");
        std::fs::write(&proof_file, "def expanded := 1\n")?;
        std::fs::write(&workspace, "Workspace fixture\n")?;
        let install = Installation::locate_in(temp.path().join("codex-home")).await?;
        let private = install.home.join("private-fixture.txt");
        std::fs::write(&private, "Private fixture\n")?;
        let cancel = CancellationToken::new();
        let resources = Resources::prepare(id, 1);
        let client = Client::start(
            observer_command(&paths, &install, &cwd, &cancel)?,
            &paths.observer.join("transcript.jsonl"),
            &paths.observer.join("stderr.log"),
            &resources,
            Role::Observer,
        )
        .await?;
        client.initialize().await?;
        let excerpts = log_excerpts(&client, &paths).await;
        let workspace = read_log(&client, &cwd, &workspace).await;
        let proof = read_log(&client, &cwd, &proof_file).await;
        let denied = read_log(&client, &cwd, &private).await;
        client.stop().await?;
        assert_eq!(
            excerpts["baseline_log"],
            json!({"exit_code": 0, "text": "Baseline fixture\n"})
        );
        assert_eq!(
            excerpts["adaptive_transcript"],
            json!({"exit_code": 0, "text": "Adaptive fixture\n"})
        );
        assert_eq!(excerpts["proof_transcript"]["text"], "Verifier fixture\n");
        assert_eq!(proof["text"], "def expanded := 1\n");
        assert_eq!(
            workspace,
            json!({"exit_code": 0, "text": "Workspace fixture\n"})
        );
        assert!(
            denied["exit_code"].as_i64().is_some_and(|code| code != 0),
            "{denied}"
        );
        assert!(denied.get("text").is_none(), "{denied}");
        Ok(())
    }

    #[test]
    fn observer_sandbox_is_strictly_readonly_across_session_paths() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let id = SessionId(uuid::Uuid::new_v4());
        let paths = SessionPaths::create(temp.path(), id, false)?;
        let codex_home = temp.path().join("codex-home");
        let work = paths.observer.join("work");
        #[cfg(target_os = "linux")]
        let cancel = CancellationToken::new();
        let access = filesystem_access(
            &paths,
            &codex_home,
            #[cfg(target_os = "linux")]
            Path::new("/bin/sh"),
            &work,
            #[cfg(target_os = "linux")]
            &cancel,
        )?;
        assert!(
            access.values().all(|mode| *mode != "write"),
            "observer sandbox must never grant write access: {access:?}"
        );
        for readable in [
            paths.input.as_path(),
            paths.baseline.as_path(),
            paths.adaptive.as_path(),
            paths.proof.as_path(),
            &paths.root.join("events.jsonl"),
        ] {
            assert_eq!(
                access.get(readable.to_str().unwrap()).copied(),
                Some("read"),
                "expected read access to {}",
                readable.display()
            );
        }
        Ok(())
    }
}
