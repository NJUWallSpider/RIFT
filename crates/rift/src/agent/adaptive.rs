use super::{
    auth::Installation,
    codex::{Client, Notification, RpcError},
    environment::{Environment, PROFILE},
};
use crate::{
    config::SolveConfig,
    runtime::{
        EventSink,
        resources::{Resources, Role},
    },
    session::SessionPaths,
};
use anyhow::{Context, Result, bail};
use rift_core::{
    controller::AdaptiveFeedback,
    event::{AgentKind, Event, Lane, LaneExit, LaneExitKind, TokenUsage},
    state::SolveSnapshot,
};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc, time::Duration};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

const INITIAL: &str = include_str!("../../../../prompts/adaptive.md");
const CONTINUATION: &str = include_str!("../../../../prompts/continuation.md");
const CONFLICT: &str = include_str!("../../../../prompts/conflict.md");

pub struct Adaptive {
    pub install: Installation,
    pub environment: Environment,
    pub paths: SessionPaths,
    pub config: Arc<SolveConfig>,
    pub sink: EventSink,
    pub snapshots: watch::Receiver<SolveSnapshot>,
    pub feedback: watch::Receiver<Option<AdaptiveFeedback>>,
    pub cancel: CancellationToken,
    pub resources: Arc<Resources>,
}

impl Adaptive {
    pub async fn run(mut self) {
        let lane = Lane::Adaptive;
        if self.sink.event(Event::LaneStarted { lane }).await.is_err() {
            return;
        }
        let result = self.run_with_restart().await;
        let mut exit = match result {
            Ok(kind) => LaneExit {
                kind,
                native_status: None,
                detail: None,
            },
            Err(error) => {
                let detail = format!("{error:#}");
                eprintln!("adaptive lane: {detail}");
                LaneExit {
                    kind: LaneExitKind::Failed,
                    native_status: None,
                    detail: Some(detail),
                }
            }
        };
        if self.resources.control(Role::Adaptive).limited() {
            exit.kind = LaneExitKind::ResourceLimited;
        }
        let _ = self.sink.event(Event::LaneExited { lane, exit }).await;
    }

    async fn run_with_restart(&mut self) -> Result<LaneExitKind> {
        let mut state = Conversation::default();
        for attempt in 0..=1 {
            if self.cancel.is_cancelled() {
                return Ok(LaneExitKind::Cancelled);
            }
            let command = self.environment.command(&self.install)?;
            let mut client = Client::start(
                command,
                &self.paths.adaptive.join("transcript.jsonl"),
                &self.paths.adaptive.join("stderr.log"),
                &self.resources,
                Role::Adaptive,
            )
            .await?;
            let result = self.attempt(&mut client, &mut state).await;
            if let (Some(thread), Some(turn)) = (&state.thread, state.turn.take()) {
                let _ = tokio::time::timeout(
                    Duration::from_millis(400),
                    client.interrupt(thread, &turn),
                )
                .await;
            }
            let cleanup = client.stop().await;
            match result {
                Ok(kind) => {
                    cleanup?;
                    return Ok(kind);
                }
                Err(_) if self.cancel.is_cancelled() => return Ok(LaneExitKind::Cancelled),
                Err(error) if attempt == 0 && retryable(&error) && !self.sink.clock.expired() => {
                    tokio::select! {
                        _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
                        _ = tokio::time::sleep(Duration::from_millis(400)) => {},
                    }
                }
                Err(error) => return Err(error),
            }
        }
        bail!("adaptive app server restart failed")
    }

    async fn attempt(
        &mut self,
        client: &mut Client,
        state: &mut Conversation,
    ) -> Result<LaneExitKind> {
        let cwd = &self.paths.workspace;
        let prepared = async {
            client.initialize().await?;
            self.environment.check(client, &self.paths).await?;
            crate::session::write_json(
                &self.paths.adaptive.join("environment.json"),
                &json!({
                    "filesystem": "restricted",
                    "network": self.config.settings.adaptive.network,
                    "backend_policy_advisory": cfg!(target_os = "macos") || self.config.settings.adaptive.network == crate::config::NetworkPolicy::On,
                    "report_transport": if cfg!(target_os = "linux") { "linux_mailbox_to_unix" } else { "unix" },
                    "allowed_backends": self.environment.allowed_backends,
                    "wheelhouse": self.environment.wheelhouse.is_some(),
                    "wheelhouse_hash": self.environment.wheelhouse.as_ref().map(|wheelhouse| &wheelhouse.hash),
                    "highs_source_hash": self.environment.highs_source.as_ref().map(|source| &source.hash),
                    "highs_source_version": self.environment.highs_source.as_ref().and_then(|source| source.version.as_ref()),
                }),
            )?;
            let resumed = if let Some(thread) = &state.thread {
                client.request("thread/resume", json!({
                    "threadId": thread, "cwd": cwd, "permissions": PROFILE, "approvalPolicy": "never",
                })).await.ok()
            } else {
                None
            };
            match resumed {
                Some(response) => Ok::<_, anyhow::Error>(response),
                None => {
                    state.usage_offset = state.total;
                    client
                        .request(
                            "thread/start",
                            json!({
                                "cwd": cwd, "permissions": PROFILE, "approvalPolicy": "never",
                                "model": self.config.settings.adaptive.model, "ephemeral": false,
                            }),
                        )
                        .await
                }
            }
        };
        let thread = tokio::select! {
            _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
            response = prepared => response?,
        };
        state.thread = Some(id(&thread, "thread")?.to_owned());
        let model = thread
            .get("model")
            .and_then(Value::as_str)
            .context("Codex omitted the selected model")?;
        self.sink
            .event(Event::AdaptiveModelSelected {
                model: model.into(),
            })
            .await?;
        let prompt = if state.turn_count == 0 {
            self.initial_prompt()
        } else {
            self.continuation_prompt()
        };
        self.start(client, state, prompt).await?;
        let mut recent_feedback = None;
        let mut consecutive_idle = 0;
        let mut retries = 0;
        let mut progressed = false;
        let mut signature = self.signature();
        loop {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
                changed = self.feedback.changed() => {
                    changed?;
                    let latest = self.feedback.borrow_and_update().clone();
                    if let Some(feedback) = latest {
                        recent_feedback = Some(feedback);
                        progressed = true;
                        if let (Some(thread), Some(turn)) = (&state.thread, &state.turn) {
                            let prompt = render(CONFLICT, &json!(recent_feedback));
                            let response = client.request("turn/steer", json!({
                                "threadId":thread, "expectedTurnId":turn, "input":text_input(prompt),
                            })).await;
                            match response {
                                Ok(_) => { recent_feedback = None; }
                                Err(error) if turn_changed(&error) => {
                                    // The queued turn/completed notification triggers the next turn.
                                }
                                Err(error) => return Err(error),
                            }
                        }
                    }
                }
                notification = client.next() => {
                    let notification = notification?;
                    if !belongs_to(&notification, state.thread.as_deref()) {
                        continue;
                    }
                    match notification.method.as_str() {
                        "thread/tokenUsage/updated" => {
                            let usage = token_usage(&notification.params)?;
                            state.total = sum_usage(state.usage_offset, usage);
                            self.sink.event(Event::TokenUsageUpdated { agent: AgentKind::Adaptive, usage: state.total }).await?;
                            let used = state.total.total().saturating_add(self.snapshots.borrow().statistics.observer_tokens);
                            if self.config.budget.token_limit.is_some_and(|limit| used >= limit) {
                                return Ok(LaneExitKind::ResourceLimited);
                            }
                        }
                        "item/completed" => {
                            let item = &notification.params["item"];
                            if matches!(item["type"].as_str(), Some("commandExecution" | "fileChange"))
                                && item["status"].as_str() == Some("completed")
                            {
                                progressed = true;
                            }
                        }
                        "turn/completed" => {
                            let turn = &notification.params["turn"];
                            if turn["id"].as_str() != state.turn.as_deref() { continue }
                            state.turn = None;
                            if self.sink.clock.expired() { return Ok(LaneExitKind::Cancelled) }
                            match turn["status"].as_str() {
                                Some("completed") => {
                                    let current = self.signature();
                                    progressed |= current != signature;
                                    signature = current;
                                    if progressed {
                                        consecutive_idle = 0;
                                    } else {
                                        consecutive_idle += 1;
                                    }
                                    progressed = false;
                                    retries = 0;
                                    if consecutive_idle >= 3 {
                                        return Ok(LaneExitKind::Completed);
                                    }
                                }
                                Some("failed") if turn_retryable(turn) && retries < 2 => {
                                    retries += 1;
                                    let delay = retry_delay(turn, retries).min(self.sink.clock.remaining());
                                    tokio::select! {
                                        _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
                                        _ = tokio::time::sleep(delay) => {},
                                    }
                                }
                                Some("interrupted") if self.cancel.is_cancelled() => return Ok(LaneExitKind::Cancelled),
                                _ => bail!("Codex turn failed with status {}", turn["status"]),
                            }
                            let prompt = recent_feedback.take()
                                .map_or_else(|| self.continuation_prompt(), |feedback| render(CONFLICT, &json!(feedback)));
                            self.start(client, state, prompt).await?;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    async fn start(&self, client: &Client, state: &mut Conversation, prompt: String) -> Result<()> {
        let response = tokio::select! {
            _ = self.cancel.cancelled() => bail!("adaptive cancelled"),
            response = client.request("turn/start", json!({
                "threadId": state.thread, "input": text_input(prompt), "permissions": PROFILE,
                "effort": self.config.settings.adaptive.effort,
            })) => response?,
        };
        state.turn = Some(id(&response, "turn")?.to_owned());
        state.turn_count += 1;
        Ok(())
    }

    fn signature(&self) -> (Option<rift_core::ClaimId>, Option<rift_core::ClaimId>) {
        let snapshot = self.snapshots.borrow();
        (
            snapshot.adaptive.primal.map(|p| p.bound.claim_id),
            snapshot.adaptive.dual.map(|d| d.claim_id),
        )
    }

    fn initial_prompt(&self) -> String {
        let config = &self.config;
        let input = &self.environment.input;
        render(
            INITIAL,
            &json!({
                "model_path": self.paths.model(),
                "model_id": self.snapshots.borrow().model_id,
                "metadata_path": input.join("model.meta.json"),
                "workspace_path": self.paths.workspace,
                "baseline_backend": config.settings.solver.backend,
                "baseline_log": input.join("baseline.log"),
                "status": self.paths.status(),
                "report_command": self.environment.report,
                "report_usage": [
                    "rift report solution solution.json", "rift report bound --value 10",
                    "rift report infeasible --evidence proof.md",
                    "rift report optimal --solution-id 17 --bound 10",
                    "rift report retract --claim-id 23", "rift status --json"
                ],
                "network_policy": config.settings.adaptive.network,
                "package_policy": config.settings.adaptive.packages,
                "backend_policy": config.settings.adaptive.backends,
            "allowed_backends": self.environment.allowed_backends,
            "wheelhouse_path": self.environment.wheelhouse.as_ref().map(|wheelhouse| &wheelhouse.path),
            "highs_source_path": self.environment.highs_source.as_ref().map(|source| &source.path),
                "cpu_threads": config.budget.adaptive_threads(), "memory_bytes": config.budget.memory_bytes,
                "remaining_seconds": self.sink.clock.remaining().as_secs_f64(),
                "trust_policy": config.trust_policy,
            }),
        )
    }

    fn continuation_prompt(&self) -> String {
        render(
            CONTINUATION,
            &json!({
                "snapshot": &*self.snapshots.borrow(),
                "remaining_seconds": self.sink.clock.remaining().as_secs_f64(),
            }),
        )
    }
}

#[derive(Default)]
struct Conversation {
    thread: Option<String>,
    turn: Option<String>,
    turn_count: u64,
    total: TokenUsage,
    usage_offset: TokenUsage,
}

pub fn freeze_prompts(root: &Path) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    for (file, prompt) in [
        ("initial.md", INITIAL),
        ("continuation.md", CONTINUATION),
        ("conflict.md", CONFLICT),
    ] {
        hash.update(file.as_bytes());
        hash.update(prompt.as_bytes());
        fs::write(root.join(file), prompt)?;
    }
    Ok(hash.finalize().to_hex().to_string())
}

pub fn render(template: &str, context: &Value) -> String {
    template.replace(
        "{{context}}",
        &serde_json::to_string_pretty(context).expect("serializable context"),
    )
}

pub fn text_input(text: String) -> Value {
    json!([{"type":"text", "text":text}])
}

pub fn id<'a>(response: &'a Value, key: &str) -> Result<&'a str> {
    response[key]["id"]
        .as_str()
        .with_context(|| format!("Codex omitted the {key} ID"))
}

fn belongs_to(notification: &Notification, thread: Option<&str>) -> bool {
    notification.params["threadId"]
        .as_str()
        .is_none_or(|id| Some(id) == thread)
}

pub fn token_usage(params: &Value) -> Result<TokenUsage> {
    let total = &params["tokenUsage"]["total"];
    let field = |field: &str| {
        total[field]
            .as_u64()
            .with_context(|| format!("Codex token usage omitted {field}"))
    };
    Ok(TokenUsage {
        input: field("inputTokens")?,
        cached_input: field("cachedInputTokens")?,
        output: field("outputTokens")?,
        reasoning: total["reasoningOutputTokens"].as_u64(),
    })
}

fn sum_usage(a: TokenUsage, b: TokenUsage) -> TokenUsage {
    TokenUsage {
        input: a.input.saturating_add(b.input),
        cached_input: a.cached_input.saturating_add(b.cached_input),
        output: a.output.saturating_add(b.output),
        reasoning: Some(
            a.reasoning
                .unwrap_or(0)
                .saturating_add(b.reasoning.unwrap_or(0)),
        ),
    }
}

fn retryable(error: &anyhow::Error) -> bool {
    if let Some(rpc) = error.downcast_ref::<RpcError>() {
        matches!(rpc.code, 429 | 500..=599 | -32603) || rpc.data["retryAfterMs"].as_u64().is_some()
    } else {
        let detail = error.to_string();
        detail.contains("disconnected")
            || detail.contains("closed its notifications")
            || detail.contains("timed out")
    }
}

fn turn_changed(error: &anyhow::Error) -> bool {
    error.downcast_ref::<RpcError>().is_some_and(|rpc| {
        let detail = rpc.message.to_ascii_lowercase();
        detail.contains("no active turn")
            || detail.contains("expected turn")
            || detail.contains("turn id mismatch")
    })
}

fn turn_retryable(turn: &Value) -> bool {
    let info = turn["error"]["codexErrorInfo"]
        .to_string()
        .to_ascii_lowercase();
    [
        "ratelimit",
        "usagelimit",
        "streamdisconnected",
        "httprequest",
        "serveroverloaded",
    ]
    .iter()
    .any(|keyword| info.contains(keyword))
}

fn retry_delay(turn: &Value, retries: u32) -> Duration {
    turn["error"]["retryAfterMs"].as_u64().map_or_else(
        || Duration::from_millis(250 * 2_u64.pow(retries)),
        Duration::from_millis,
    )
}
