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
        proof_updates::ProofMessage,
        resources::{Resources, Role},
    },
    session::SessionPaths,
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::state::{EffectiveBounds, LaneStatus, SessionPhase, SolveSnapshot};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};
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
    pub proof_updates: watch::Receiver<crate::runtime::proof_updates::Updates>,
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
        let mut proof_cursor = 0;
        let mut message_cursor = 0;
        let mut trigger = "initial";
        let min = Duration::from_secs(observer.min_interval_seconds);
        let max = Duration::from_secs(observer.max_interval_seconds);
        while self.running() {
            // Capture stamps before reading. Work arriving while a report is
            // being generated must remain eligible for the next turn.
            let logs = LogStamps::read(&self.paths);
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
            let mut next_cursor = message_cursor;
            let (proof_progress, proof_messages, candidate) = {
                let updates = self.proof_updates.borrow_and_update();
                (
                    updates.since(&mut proof_cursor),
                    updates.messages_since(&mut next_cursor),
                    updates.last_candidate.clone(),
                )
            };
            let review = proof_messages.iter().rev().find(|m| m.questions_adaptive());
            let snapshot = self.snapshots.borrow().clone();
            let signature = Signature::from(&snapshot);
            let context = json!({
                "language": language,
                "trigger": if review.is_some() { "proof_review" } else { trigger },
                "proof_messages": proof_messages,
                "readable_paths": readable_paths(&self.paths),
                "proof_progress": proof_progress,
                "candidate_assessment": candidate.and_then(|q| snapshot.assess_proof(q.as_deref())),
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
            let report = if let Some(active) = &mut conversation {
                match self.summarize(active, prompt).await {
                    Ok(Some(text)) => Some((text, "observer")),
                    Ok(None) => None,
                    Err(error) => {
                        eprintln!("observer uses deterministic progress summaries: {error:#}");
                        if let Some(active) = conversation.take() {
                            active.stop().await;
                        }
                        Some((
                            summary(&snapshot, &language, &proof_progress),
                            "controller_summary",
                        ))
                    }
                }
            } else {
                Some((
                    summary(&snapshot, &language, &proof_progress),
                    "controller_summary",
                ))
            };
            if !self.running() {
                break;
            }
            if let Some((text, source)) = prioritize_review(report, review, &language) {
                self.publish(&mut output, text, source).await?;
            }
            message_cursor = next_cursor;
            let Some(next_trigger) = self.wait_for_progress(signature, logs, min, max).await?
            else {
                break;
            };
            trigger = next_trigger;
        }
        // A correction can arrive during generation or the minimum interval.
        // Preserve its attribution even if the solve ends before another turn.
        let pending = self
            .proof_updates
            .borrow()
            .messages_since(&mut message_cursor);
        if let Some(message) = pending.iter().rev().find(|m| m.questions_adaptive()) {
            self.publish(
                &mut output,
                review_summary(message, &language),
                "proof_message",
            )
            .await?;
        }
        // Verification can end a solve before the next model turn. Use
        // only the frozen outcome and never delay it for a closing turn.
        let final_text = verified_summary(
            &self.snapshots.borrow(),
            &language,
            &self.proof_updates.borrow(),
        );
        if let Some(text) = final_text {
            self.publish(&mut output, text, "controller_summary")
                .await?;
        }
        if let Some(active) = conversation {
            active.stop().await;
        }
        Ok(())
    }

    async fn publish(
        &self,
        output: &mut tokio::fs::File,
        text: String,
        source: &str,
    ) -> Result<()> {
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
        logs: LogStamps,
        min: Duration,
        max: Duration,
    ) -> Result<Option<&'static str>> {
        let mut poll =
            tokio::time::interval_at(tokio::time::Instant::now() + min, Duration::from_secs(1));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let heartbeat = tokio::time::sleep(max);
        tokio::pin!(heartbeat);
        let mut ready = false;
        loop {
            if !self.running() {
                return Ok(None);
            }
            if ready {
                if self.proof_updates.has_changed()? {
                    return Ok(Some("proof_progress"));
                }
                if Signature::from(&*self.snapshots.borrow()) != previous {
                    return Ok(Some("progress"));
                }
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return Ok(None),
                _ = &mut heartbeat => return Ok(Some("heartbeat")),
                _ = poll.tick() => {
                    ready = true;
                    let current = LogStamps::read(&self.paths);
                    if current.proof != logs.proof || self.proof_updates.has_changed()? {
                        return Ok(Some("proof_progress"));
                    }
                    if current != logs {
                        return Ok(Some("progress"));
                    }
                }
                changed = self.proof_updates.changed(), if ready => {
                    changed?;
                    return Ok(Some("proof_progress"));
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

fn readable_paths(paths: &SessionPaths) -> Value {
    let mut result = json!({
        "status": paths.status(),
        "events": paths.root.join("events.jsonl"),
        "manifest": paths.root.join("manifest.json"),
        "baseline_log": paths.input.join("baseline.log"),
        "adaptive_workspace": paths.workspace,
        "adaptive_transcript": paths.adaptive.join("transcript.jsonl"),
    });
    if paths.proof_research().is_file() {
        result["proof_workspace"] = json!(paths.proof_workspace());
        result["proof_transcript"] = json!(paths.proof_research());
        result["draft_receipts"] = json!(paths.draft_receipts());
    }
    result
}

async fn log_excerpts(client: &Client, paths: &SessionPaths) -> Value {
    let cwd = paths.observer.join("work");
    let baseline = paths.input.join("baseline.log");
    let adaptive = paths.adaptive.join("transcript.jsonl");
    let proof = paths.proof_research();
    let (baseline, adaptive, proof) = tokio::join!(
        read_log(client, &cwd, &baseline),
        read_log(client, &cwd, &adaptive),
        async {
            if proof.is_file() {
                Some(read_log(client, &cwd, &proof).await)
            } else {
                None
            }
        }
    );
    let mut excerpts = json!({"baseline_log": baseline, "adaptive_transcript": adaptive});
    if let Some(proof) = proof {
        excerpts["proof_transcript"] = proof;
    }
    excerpts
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
    events
}

type Stamp = Option<(std::time::SystemTime, u64)>;

#[derive(PartialEq)]
struct LogStamps {
    baseline: Stamp,
    adaptive: Stamp,
    proof: [Stamp; 2],
}
impl LogStamps {
    fn read(paths: &SessionPaths) -> Self {
        let stamp = |path: std::path::PathBuf| {
            let metadata = path.symlink_metadata().ok()?;
            Some((metadata.modified().ok()?, metadata.len()))
        };
        Self {
            baseline: stamp(paths.input.join("baseline.log")),
            adaptive: stamp(paths.adaptive.join("transcript.jsonl")),
            proof: [
                stamp(paths.proof_research()),
                stamp(paths.proof_workspace()),
            ],
        }
    }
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

fn prioritize_review(
    report: Option<(String, &'static str)>,
    review: Option<&ProofMessage>,
    language: &str,
) -> Option<(String, &'static str)> {
    if let Some(message) = review
        && !matches!(&report, Some((text, "observer")) if ProofMessage::mentions_review(text))
    {
        return Some((review_summary(message, language), "proof_message"));
    }
    report
}

fn review_summary(message: &ProofMessage, language: &str) -> String {
    // Quote only the already filtered, completed public message. Don't infer
    // that a flaw in an argument is a counterexample to its conclusion.
    let text = message
        .text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let quote: String = text.chars().take(360).collect();
    let end = if quote.len() < text.len() { "…" } else { "" };
    if is_chinese(language) {
        format!("Proof 报告「{quote}{end}」这一步需要补证，尚不能据此否定原结论。")
    } else {
        format!(
            "Proof reports “{quote}{end}” This step needs further justification. The concern alone does not refute the conclusion."
        )
    }
}

fn proof_subject(zh: bool, goal: Option<u64>) -> String {
    match (zh, goal) {
        (true, Some(id)) => format!("目标 G{id} 的正式证明"),
        (true, None) => "Proof 独立提交的证明".into(),
        (false, Some(id)) => format!("The formal proof for G{id}"),
        (false, None) => "The independently submitted proof".into(),
    }
}

fn verified_summary(
    snapshot: &SolveSnapshot,
    language: &str,
    updates: &crate::runtime::proof_updates::Updates,
) -> Option<String> {
    if snapshot.termination.as_ref()?.basis != rift_core::proof::Basis::Verift
        || snapshot.proof.status != rift_core::proof::ProofStatus::Verified
    {
        return None;
    }
    let evidence = snapshot.proof.evidence.as_ref()?;
    let id = evidence.attempt.goal;
    let level = &evidence.level;
    let zh = is_chinese(language);
    let claim = match (&evidence.proved, zh) {
        (None, true) => "原模型不可行".to_string(),
        (None, false) => "infeasibility of the original model".to_string(),
        (Some(bound), true) => format!("原模型的对偶界 {bound}"),
        (Some(bound), false) => format!("a dual bound of {bound} for the original model"),
    };
    let subject = proof_subject(zh, updates.issued_id(id));
    Some(if zh {
        format!("{subject}通过 VERIFT（{level}）核验，Controller 已据此确认{claim}。")
    } else {
        format!("{subject} passed VERIFT ({level}). The Controller confirmed {claim}.")
    })
}

fn summary(snapshot: &SolveSnapshot, language: &str, updates: &[Value]) -> String {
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
    let mut text = if zh {
        format!("已用时 {seconds} 秒。已核验可行解目标 {primal}，当前对偶界 {dual}。")
    } else {
        format!("{seconds} s elapsed. Verified primal {primal}. Effective dual {dual}.")
    };
    if snapshot.termination.is_none()
        && let Some(goal) = &snapshot.proof.goal
    {
        let id = goal.id;
        text += &if zh {
            format!(" 证明目标 G{id} 仍在处理。")
        } else {
            format!(" Proof goal G{id} is active.")
        };
    }
    for event in updates.iter().rev() {
        let (cn, en) = match event["type"].as_str() {
            Some("verification_progress") => {
                let stage = crate::runtime::proof_updates::verification_stage(event, zh);
                let secs = event["verification_ms"].as_u64().unwrap_or_default() / 1000;
                text += &if zh {
                    format!(" VERIFT 核验已用 {secs} 秒，{stage}。")
                } else {
                    format!(" VERIFT · {stage} · {secs} s elapsed.")
                };
                break;
            }
            Some("proof_checked") if event["code"] == "INCUMBENT_CONFLICT" => (
                "候选证明目标与已核验可行解冲突，已停止本次核验。",
                "Verification stopped because the target conflicts with the incumbent.",
            ),
            Some("proof_candidate") if event["assessment"]["would_close"] == true => (
                "候选界达到结案门槛，仍需正式核验。",
                "The candidate meets the gap requirement and still needs verification.",
            ),
            Some("proof_checked") if event["cancelled"] == true => {
                ("本次核验已取消。", "Verification cancelled.")
            }
            Some("proof_submitted") if event["independent"] == true => (
                "Proof 已独立提交证明，等待核验。",
                "An independent proof was submitted for verification.",
            ),
            Some("proof_submitted") => (
                "正式证明已提交核验。",
                "A formal proof was submitted for verification.",
            ),
            Some("proof_checked") if event["verified"] == true => (
                "本次提交通过核验，结案以 Controller 裁决为准。",
                "This attempt passed verification. The Controller determines the outcome.",
            ),
            Some("proof_checked") => (
                "本次提交未通过核验。",
                "This attempt did not pass verification.",
            ),
            Some("proof_goal_invalidated") => (
                "反例使先前证明目标失效。",
                "A witness invalidated the previous goal.",
            ),
            Some("draft") => match event["status"].as_str() {
                Some("resolved") if event["operation"] == "prefetch" => (
                    "已取得所选辅助问题的求解事实，原命题仍需证明。",
                    "The requested solver premises are ready. The original claim still needs proof.",
                ),
                Some("preparing") if event["operation"] == "prefetch" => (
                    "正在获取辅助问题的求解事实。",
                    "The proof session is requesting solver premises.",
                ),
                Some("unverified") if event["code"] == "MISSING_FACT" => (
                    "所需的求解事实暂时无法复用。",
                    "A requested solver fact is unavailable for reuse.",
                ),
                Some("checked") => (
                    "Lean 草稿已通过编译，尚未完成完整核验。",
                    "The Lean draft compiled. Full verification is still pending.",
                ),
                Some("preparing") => ("正在检查证明草稿。", "A draft check is running."),
                Some("rejected") if event["lean_error"].is_object() => {
                    let e = &event["lean_error"];
                    let place = format!(
                        "{}:{}:{}",
                        e["file"].as_str().unwrap_or_default(),
                        e["line"],
                        e["column"]
                    );
                    let message = e["message"].as_str().unwrap_or_default();
                    text += &if zh {
                        format!(" Lean 草稿在 {place} 报错，{message}。")
                    } else {
                        format!(" Lean draft failed at {place} ({message}).")
                    };
                    break;
                }
                Some("unverified" | "rejected") => {
                    ("本次草稿检查未通过。", "A draft check did not pass.")
                }
                _ => (
                    "草稿检查已完成，仍需运行 verify。",
                    "Draft check complete. Full verification still needs verify.",
                ),
            },
            _ => continue,
        };
        text.push(' ');
        text += if zh { cn } else { en };
        break;
    }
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
    ] {
        access.insert(string(path)?, "read");
    }
    // Never grant the proof-agent root, which also holds a mailbox,
    // local VERIFT state, prompts and the complete RPC transcript.
    if paths.proof_research().is_file() {
        for path in [
            paths.proof_workspace(),
            paths.proof_research(),
            paths.draft_receipts(),
        ] {
            access.insert(string(&path)?, "read");
        }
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
    fn a_missed_correction_is_reported_and_attributed_without_refuting_the_bound() {
        let message = ProofMessage {
            elapsed_ms: 130_000,
            text: "Adaptive 漏掉了工期为 1 的矩形 16。原面积计算不成立，需要检查剩余两种延迟组合。"
                .into(),
        };
        assert!(message.questions_adaptive());
        for report in [
            None,
            Some(("正在编译 Lean。".into(), "observer")),
            Some(("Adaptive 的候选下界仍待核验。".into(), "observer")),
            Some(("仍在求解。".into(), "controller_summary")),
        ] {
            let (text, source) = prioritize_review(report, Some(&message), "zh").unwrap();
            assert_eq!(source, "proof_message");
            for detail in [
                "Proof",
                "Adaptive",
                "矩形 16",
                "两种延迟组合",
                "尚不能据此否定原结论",
            ] {
                assert!(text.contains(detail));
            }
        }
        let explanation = Some((
            "Adaptive 漏算了矩形 16，需要重新检查延迟组合。".into(),
            "observer",
        ));
        assert_eq!(
            prioritize_review(explanation.clone(), Some(&message), "zh"),
            explanation
        );
        assert!(prioritize_review(None, None, "zh").is_none());
    }

    #[test]
    fn proof_log_alone_changes_the_progress_stamp() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let paths = SessionPaths::create(temp.path(), SessionId(uuid::Uuid::new_v4()), false)?;
        paths.proof_paths()?;
        let before = LogStamps::read(&paths);
        std::fs::write(paths.proof_research(), "Lean checked a lemma")?;
        let after = LogStamps::read(&paths);
        assert_ne!(before.proof, after.proof);
        assert_eq!(before.adaptive, after.adaptive);
        assert_eq!(before.baseline, after.baseline);
        assert!(after == LogStamps::read(&paths));
        Ok(())
    }

    #[test]
    fn fallback_distinguishes_drafts_and_failed_attempts_from_success() -> Result<()> {
        use rift_core::{
            ModelId,
            bounds::{Finite, ObjectiveSense},
            controller::Controller,
            state::ControllerConfig,
        };
        let controller = Controller::new(
            SessionId(uuid::Uuid::new_v4()),
            ControllerConfig {
                model_id: ModelId::of(b"fixture"),
                objective_sense: ObjectiveSense::Minimize,
                relative_gap_limit: Finite::ZERO,
                time_limit_ms: 5000,
            },
        )?;
        let snapshot = controller.snapshot();
        let draft = json!({"type":"draft","status":"accepted","theorem_hit":true});
        let check = json!({"type":"draft","operation":"check_lean","status":"checked"});
        assert!(summary(snapshot, "zh", &[check]).contains("已通过编译"));
        let ready =
            json!({"type":"draft","operation":"prefetch","status":"resolved","fact_hits":7});
        assert!(summary(snapshot, "zh", &[ready]).contains("原命题仍需证明"));
        let miss = json!({"type":"draft","operation":"prefetch","status":"unverified","code":"MISSING_FACT"});
        assert!(summary(snapshot, "en", &[miss]).contains("unavailable for reuse"));
        let checked = json!({"type":"proof_checked","verified":false});
        assert!(summary(snapshot, "zh", &[draft]).contains("仍需运行 verify"));
        assert!(summary(snapshot, "en", &[checked]).contains("did not pass"));
        assert!(verified_summary(snapshot, "zh", &Default::default()).is_none());
        Ok(())
    }

    #[test]
    fn independent_verification_does_not_turn_an_event_into_a_goal() {
        for zh in [true, false] {
            let direct = proof_subject(zh, None);
            assert!(!direct.contains('G'));
            assert!(direct.contains(if zh { "独立提交" } else { "independently" }));
            assert!(proof_subject(zh, Some(1)).contains("G1"));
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
        let proof = paths.proof_paths()?;
        let lean = proof.workspace.join("Solution.lean");
        let receipt = paths.draft_receipts().join("D1.json");
        std::fs::write(&lean, "import Generated.Spec")?;
        std::fs::write(&receipt, "public draft")?;
        std::fs::write(paths.proof_research(), "Proof fixture")?;
        let forbidden = [
            proof.root.join("draft-state/key"),
            proof.root.join("reports/message"),
            proof.root.join("transcript.jsonl"),
            paths.root.join("private-state/issuer"),
            paths.root.join("proof/A1/policy.json"),
        ];
        for file in &forbidden {
            std::fs::create_dir_all(file.parent().unwrap())?;
            std::fs::write(file, "internal fixture")?;
        }
        let link = proof.workspace.join("hidden");
        std::os::unix::fs::symlink(&forbidden[0], &link)?;
        std::fs::write(&baseline, "Baseline fixture\n")?;
        std::fs::write(
            paths.adaptive.join("transcript.jsonl"),
            "Adaptive fixture\n",
        )?;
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
        assert_eq!(
            excerpts["proof_transcript"]["text"], "Proof fixture",
            "{excerpts}"
        );
        assert_eq!(
            read_log(&client, &cwd, &lean).await["text"],
            "import Generated.Spec"
        );
        assert_eq!(
            read_log(&client, &cwd, &receipt).await["text"],
            "public draft"
        );
        for file in forbidden.iter().chain([&link]) {
            let result = read_log(&client, &cwd, file).await;
            assert!(
                result["exit_code"].as_i64().is_some_and(|code| code != 0),
                "{file:?} {result}"
            );
        }
        let write = client
            .request(
                "command/exec",
                json!({
                    "command":["/bin/sh","-c",r#"echo modified >> "$1""#,"probe",lean],
                    "cwd":cwd,"permissionProfile":PROFILE,"timeoutMs":3000
                }),
            )
            .await?;
        assert_ne!(write["exitCode"], 0, "{write}");
        assert_eq!(std::fs::read_to_string(&lean)?, "import Generated.Spec");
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
        assert!(readable_paths(&paths).get("proof_workspace").is_none());
        let proof = paths.proof_paths()?;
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
        assert!(!access.contains_key(proof.root.to_str().unwrap()));
        for readable in [
            &paths.proof_research(),
            &paths.draft_receipts(),
            proof.workspace.as_path(),
            paths.input.as_path(),
            paths.baseline.as_path(),
            paths.adaptive.as_path(),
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
