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
    event::BindingStatus,
    state::{EffectiveBounds, LaneStatus, SessionPhase, SolveSnapshot},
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
fn prompts(language: &str, no_verify: bool) -> (&'static str, &'static str) {
    if no_verify {
        let prompt = if is_chinese(language) {
            include_str!("../../../../prompts/observer.no-verify.zh.md")
        } else {
            include_str!("../../../../prompts/observer.no-verify.en.md")
        };
        return (prompt, "```json\n{{observer_json}}\n```");
    }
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
        let (system_prompt, update_template) =
            prompts(&language, self.config.settings.solver.no_verify);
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
        let baseline_log = (!self.config.settings.solver.no_baseline)
            .then(|| self.paths.input.join("baseline.log"));
        while self.running() {
            let read_at = Instant::now();
            let excerpts = match &conversation {
                Some(active) => tokio::select! {
                    _ = self.cancel.cancelled() => break,
                    excerpts = log_excerpts(&active.client, &self.paths, baseline_log.as_deref()) => excerpts,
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
                    "baseline_log": baseline_log,
                    "adaptive_workspace": self.paths.workspace,
                    "adaptive_transcript": self.paths.adaptive.join("transcript.jsonl"),
                    "bindings": self.paths.bindings,
                },
                "log_excerpts": excerpts,
                "display_bounds": snapshot.display_bounds(),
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
            previous_snapshot = Some(snapshot);
            // A failed turn may have taken time, and a heartbeat may have no
            // new solver event. Read the current bounds and clock at fallback.
            let fallback = || {
                let current = self.snapshots.borrow();
                (
                    summary(&current, &language, self.clock.elapsed()),
                    "controller_summary",
                )
            };
            let (text, source) = if let Some(active) = &mut conversation {
                match self.summarize(active, prompt).await {
                    Ok(Some(text)) => Some((text, "observer")),
                    Ok(None) => None,
                    Err(error) => {
                        eprintln!("observer uses deterministic progress summaries: {error:#}");
                        if let Some(active) = conversation.take() {
                            active.stop().await;
                        }
                        Some(fallback())
                    }
                }
            } else {
                Some(fallback())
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
                        || (!self.config.settings.solver.no_baseline && log_modified(&self.paths.input.join("baseline.log"), read_at))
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
        let thread = client
            .request(
                "thread/start",
                json!({
                    "cwd":cwd, "permissions":PROFILE, "approvalPolicy":"never",
                    "model":self.config.settings.observer.model, "ephemeral":true, "dynamicTools":[],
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

async fn log_excerpts(client: &Client, paths: &SessionPaths, baseline: Option<&Path>) -> Value {
    let cwd = paths.observer.join("work");
    let adaptive = paths.adaptive.join("transcript.jsonl");
    let (baseline, adaptive) = tokio::join!(
        async {
            match baseline {
                Some(path) => read_log(client, &cwd, path).await,
                None => Value::Null,
            }
        },
        read_log(client, &cwd, &adaptive),
    );
    json!({"baseline_log": baseline, "adaptive_transcript": adaptive})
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
    agent_goal: Option<(rift_core::state::AgentGoalStatus, u64)>,
    binding: Option<(u64, BindingStatus)>,
    proof: (Option<u64>, rift_core::proof::ProofStatus, u64),
}

impl From<&SolveSnapshot> for Signature {
    fn from(state: &SolveSnapshot) -> Self {
        Self {
            bounds: state.effective,
            baseline: state.baseline.status,
            adaptive: state.adaptive.status,
            agent_goal: state
                .adaptive
                .goal
                .as_ref()
                .map(|g| (g.status, g.blocked_count)),
            binding: state.binding.as_ref().map(|b| (b.revision, b.status)),
            proof: (state.proof.id(), state.proof.status, state.proof.attempts),
        }
    }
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
    let bounds = current.display_bounds();
    let old = previous.display_bounds();
    if bounds.dual != old.dual
        && let Some(dual) = bounds.dual
    {
        events.push(format!(
            "display_dual:{} ({:?}, {:?})",
            dual.value.get(),
            dual.source,
            dual.trust
        ));
    }
    if bounds.provisional != old.provisional
        && let Some(report) = bounds.provisional
    {
        events.push(format!("provisional_dual:{}", report.dual.get()));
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
    if current.adaptive.goal != previous.adaptive.goal
        && let Some(goal) = &current.adaptive.goal
    {
        events.push(format!(
            "adaptive_goal:{:?}:blocks={}:resumes={}",
            goal.status, goal.blocked_count, goal.resume_count
        ));
    }
    if current.binding != previous.binding
        && let Some(binding) = &current.binding
    {
        events.push(format!("binding:{}:{:?}", binding.revision, binding.status));
    }
    if current.proof != previous.proof {
        events.push(format!(
            "proof:{:?}:{}:{:?}",
            current.proof.id(),
            current.proof.attempts,
            current.proof.status
        ));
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
        .find_map(|key| std::env::var(key).ok().filter(|s| !s.is_empty()))
        .unwrap_or_default();
    if is_chinese(&locale) {
        "Chinese".into()
    } else {
        "English".into()
    }
}

pub(crate) fn summary(snapshot: &SolveSnapshot, language: &str, elapsed_ms: u64) -> String {
    let bounds = snapshot.display_bounds();
    let primal = bounds
        .primal
        .map_or("—".into(), |p| p.value.get().to_string());
    let dual = bounds
        .dual
        .map_or("—".into(), |d| d.value.get().to_string());
    let seconds = elapsed_ms / 1_000;
    let zh = is_chinese(language);
    let pick = |en, cn| if zh { cn } else { en };
    let reported = bounds
        .dual
        .is_some_and(|d| d.trust == rift_core::claim::TrustLevel::AgentReported);
    let mut text = if zh {
        let label = if reported {
            "未证报告"
        } else {
            "对偶界"
        };
        format!("已用时 {seconds} 秒。已核验可行解目标 {primal}，{label} {dual}。")
    } else {
        let label = if reported {
            "Unverified Agent report"
        } else {
            "Effective dual"
        };
        format!("{seconds} s elapsed. Verified primal {primal}. {label} {dual}.")
    };
    let gap = crate::tui::gap_text(bounds.gap);
    if zh {
        text.push_str(&format!(
            "{} {gap}。",
            if reported { "报告间隙" } else { "间隙" }
        ));
    } else {
        text.push_str(&format!(
            " {} {gap}.",
            if reported { "Reported gap" } else { "Gap" }
        ));
    }
    if let Some(report) = bounds.provisional {
        let value = report.dual.get();
        let report_gap = crate::tui::gap_text(report.gap);
        if zh {
            text.push_str(&format!(
                "Agent 报告 {value}，报告间隙 {report_gap}，尚未证明。"
            ));
        } else {
            text.push_str(&format!(
                " Agent reported {value} (gap {report_gap}), still unverified."
            ));
        }
    }
    if snapshot.proof_finished_ms.is_none()
        && let Some(target) = snapshot.proof.goal.as_ref().and_then(|g| g.dual)
    {
        let sign = match snapshot.objective_sense {
            rift_core::bounds::ObjectiveSense::Minimize => "≥",
            rift_core::bounds::ObjectiveSense::Maximize => "≤",
        };
        let target = target.get();
        if zh {
            text.push_str(&format!("证明目标 {sign} {target}。"));
        } else {
            text.push_str(&format!(" Proof target {sign} {target}."));
        }
    }
    if let Some(binding) = &snapshot.binding {
        let status = match binding.status {
            BindingStatus::Checking => pick("in progress", "核对中"),
            BindingStatus::Passed => pick("matched", "一致"),
            BindingStatus::Failed => pick("failed", "未通过"),
            BindingStatus::Interrupted => pick("interrupted", "已中断"),
        };
        if zh {
            text.push_str(&format!("模型绑定 #{} {status}。", binding.revision));
        } else {
            text.push_str(&format!(" Model binding #{} {status}.", binding.revision));
        }
    }
    use rift_core::proof::ProofStatus;
    text.push_str(match snapshot.proof.status {
        ProofStatus::Idle => "",
        ProofStatus::Preparing => pick(" Preparing proof goal.", "正在生成证明目标。"),
        ProofStatus::AwaitingProof => pick(" Awaiting a proof.", "已派发证明目标。"),
        ProofStatus::Replaying => pick(" Lean Replay in progress.", "正在独立重放证明。"),
        ProofStatus::Rejected => pick(" Proof check failed.", "证明未通过验收。"),
        ProofStatus::Verified if snapshot.proof_finished_ms.is_none() => pick(
            " Proof check passed. Waiting for the controller decision.",
            "核验通过，等待终止判定。",
        ),
        ProofStatus::Verified
            if snapshot
                .proof
                .replay
                .as_ref()
                .is_some_and(|r| r.solver_premise_count > 0) =>
        {
            pick(
                " Lean proof accepted with session solver premises.",
                "证明已通过验收，依赖本次会话的求解器结论。",
            )
        }
        ProofStatus::Verified => pick(
            " Lean verified the goal on the model bound to the MPS.",
            "已绑定原始 MPS 的模型通过了 Lean 证明验收。",
        ),
        ProofStatus::Interrupted => pick(" Proof check interrupted.", "证明验收已中断。"),
    });
    text
}

pub fn freeze_prompt(
    paths: &SessionPaths,
    language_setting: &str,
    no_verify: bool,
) -> Result<String> {
    let (prompt, update) = prompts(&language(language_setting), no_verify);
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
        paths.bindings.as_path(),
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

    #[test]
    fn no_verify_observer_distinguishes_reports_from_checked_solutions() {
        for lang in ["en", "zh"] {
            let (prompt, update) = prompts(lang, true);
            assert!(prompt.contains("MIPLIB") && prompt.contains("Agent"));
            assert!(update.contains("{{observer_json}}"));
            assert!(!update.contains("snapshot.proof"));
            assert_ne!(prompt, prompts(lang, false).0);
        }
    }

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
        let receipt = paths.bindings.join("receipt.json");
        std::fs::write(&receipt, "Binding fixture\n")?;
        std::fs::write(&workspace, "Workspace fixture\n")?;
        let install = Installation::locate_in(temp.path().join("codex-home")).await?;
        let private = install.home.join("private-fixture.txt");
        std::fs::write(&private, "Private fixture\n")?;
        let cancel = CancellationToken::new();
        let resources = Resources::prepare(
            id,
            crate::config::ResourceBudget {
                baseline_threads: 1,
                adaptive_threads: 1,
                time_limit: Duration::from_secs(60),
                memory_limit_mib: None,
            },
        )?;
        let client = Client::start(
            observer_command(&paths, &install, &cwd, &cancel)?,
            &paths.observer.join("transcript.jsonl"),
            &paths.observer.join("stderr.log"),
            &resources,
            Role::Observer,
        )
        .await?;
        client.initialize().await?;
        let excerpts = log_excerpts(&client, &paths, Some(&baseline)).await;
        let workspace = read_log(&client, &cwd, &workspace).await;
        let binding = read_log(&client, &cwd, &receipt).await;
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
        assert_eq!(binding["text"], "Binding fixture\n");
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
            paths.bindings.as_path(),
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
