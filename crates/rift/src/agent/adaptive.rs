use super::{
    auth::Installation,
    codex::{Client, RpcError},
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
        let result = self.run_session().await;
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

    async fn run_session(&mut self) -> Result<LaneExitKind> {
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
        let result = self.solve(&mut client).await;
        let cleanup = client.stop().await;
        match result {
            Ok(kind) => {
                cleanup?;
                Ok(kind)
            }
            Err(_) if self.cancel.is_cancelled() => Ok(LaneExitKind::Cancelled),
            Err(error) => Err(error),
        }
    }

    async fn solve(&mut self, client: &mut Client) -> Result<LaneExitKind> {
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
                    "python_environment": self.environment.python_context(),
                    "highs_source_hash": self.environment.highs_source.as_ref().map(|source| &source.hash),
                    "highs_source_version": self.environment.highs_source.as_ref().and_then(|source| source.version.as_ref()),
                }),
            )?;
            client
                .request(
                    "thread/start",
                    json!({
                        "cwd": cwd, "permissions": PROFILE, "approvalPolicy": "never",
                        "model": self.config.settings.adaptive.model, "ephemeral": false,
                    }),
                )
                .await
        };
        let thread = tokio::select! {
            _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
            response = prepared => response?,
        };
        let thread_id = id(&thread, "thread")?;
        let model = thread
            .get("model")
            .and_then(Value::as_str)
            .context("Codex omitted the selected model")?;
        self.sink
            .event(Event::AdaptiveModelSelected {
                model: model.into(),
            })
            .await?;
        let turn = tokio::select! {
            _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
            response = client.request("turn/start", json!({
                "threadId": thread_id, "input": text_input(self.initial_prompt()), "permissions": PROFILE,
                "effort": self.config.settings.adaptive.effort,
            })) => response?,
        };
        let turn_id = id(&turn, "turn")?;
        let mut finished = false;
        let result = async {
            loop {
                tokio::select! {
                    biased;
                    _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
                    changed = self.feedback.changed() => {
                        changed?;
                        let feedback = self.feedback.borrow_and_update().clone();
                        if let Some(feedback) = feedback {
                            let prompt = render(CONFLICT, &json!(feedback));
                            let response = tokio::select! {
                                _ = self.cancel.cancelled() => return Ok(LaneExitKind::Cancelled),
                                response = client.request("turn/steer", json!({
                                    "threadId":thread_id, "expectedTurnId":turn_id, "input":text_input(prompt),
                                })) => response,
                            };
                            if let Err(error) = response && !turn_changed(&error) {
                                return Err(error);
                            }
                        }
                    }
                    notification = client.next() => {
                        let notification = notification?;
                        let params = notification.params;
                        if params["threadId"].as_str().is_some_and(|id| id != thread_id) {
                            continue;
                        }
                        match notification.method.as_str() {
                            "thread/tokenUsage/updated" => {
                                let usage = token_usage(&params)?;
                                self.sink.event(Event::TokenUsageUpdated { agent: AgentKind::Adaptive, usage }).await?;
                                let used = usage.total().saturating_add(self.snapshots.borrow().statistics.observer_tokens);
                                if self.config.budget.token_limit.is_some_and(|limit| used >= limit) {
                                    return Ok(LaneExitKind::ResourceLimited);
                                }
                            }
                            "turn/completed" if params["turn"]["id"].as_str() == Some(turn_id) => {
                                finished = true;
                                if self.cancel.is_cancelled() || self.sink.clock.expired() {
                                    return Ok(LaneExitKind::Cancelled);
                                }
                                if params["turn"]["status"] == "completed" {
                                    return Ok(LaneExitKind::Completed);
                                }
                                bail!("Codex turn failed with status {}", params["turn"]["status"]);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        .await;
        if !finished {
            let _ = tokio::time::timeout(
                Duration::from_millis(400),
                client.interrupt(thread_id, turn_id),
            )
            .await;
        }
        result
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
            "python_environment": self.environment.python_context(),
            "highs_source_path": self.environment.highs_source.as_ref().map(|source| &source.path),
                "cpu_threads": config.budget.adaptive_threads(), "memory_bytes": config.budget.memory_bytes,
                "remaining_seconds": self.sink.clock.remaining().as_secs_f64(),
                "trust_policy": config.trust_policy,
            }),
        )
    }
}

pub fn freeze_prompts(root: &Path) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    for (file, prompt) in [("initial.md", INITIAL), ("conflict.md", CONFLICT)] {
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

fn turn_changed(error: &anyhow::Error) -> bool {
    error.downcast_ref::<RpcError>().is_some_and(|rpc| {
        let detail = rpc.message.to_ascii_lowercase();
        detail.contains("no active turn")
            || detail.contains("expected turn")
            || detail.contains("turn id mismatch")
    })
}
