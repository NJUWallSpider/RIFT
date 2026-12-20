use super::{
    auth::Installation,
    codex::{Client, Notification, RpcError},
    environment::{AGENT_API, Environment, PROFILE},
};
use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    config::SolveConfig,
    runtime::{
        EventSink,
        resources::{Resources, Role},
    },
    session::SessionPaths,
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    controller::AdaptiveFeedback,
    event::{
        AgentKind, BindingStatus, Event, Lane, LaneExit, LaneExitKind, ModelBinding, TokenUsage,
    },
    state::SolveSnapshot,
};
use serde_json::{Value, json};
use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

const ADAPTIVE: &str = include_str!("../../../../prompts/adaptive.md");
const GOAL: &str = include_str!("../../../../prompts/adaptive-goal.md");
const CONTEXT: &str = include_str!("../../../../prompts/context.md");
const FEEDBACK: &str = include_str!("../../../../prompts/feedback.md");

pub struct Adaptive {
    pub install: Installation,
    pub environment: Environment,
    pub paths: SessionPaths,
    pub config: Arc<SolveConfig>,
    pub baseline_version: String,
    pub sink: EventSink,
    pub snapshots: watch::Receiver<SolveSnapshot>,
    pub feedback: watch::Receiver<Option<AdaptiveFeedback>>,
    pub stop: CancellationToken,
    pub resources: Arc<Resources>,
}

impl Adaptive {
    pub async fn run(
        mut self,
        bindings: mpsc::Receiver<ModelBinding>,
        solves: mpsc::Receiver<crate::proof::solver::Job>,
        artifacts: Arc<ArtifactStore>,
    ) {
        let lane = Lane::Adaptive;
        if self.sink.event(Event::LaneStarted { lane }).await.is_err() {
            return;
        }
        let prepared = tokio::select! {
            biased;
            _ = self.stop.cancelled() => Ok(None),
            result = self.environment.prepare_lean(&self.paths, &self.config) =>
                result.and_then(|()| self.environment.replay(self.snapshots.borrow().session_id)),
        };
        // Warm the kernel while Python and Codex start. If the client disconnects
        // after a submission, still deliver its verdict to the controller.
        match prepared {
            Ok(Some(replay)) => {
                let service = replay.clone().serve(
                    solves,
                    self.snapshots.clone(),
                    self.sink.clone(),
                    &artifacts,
                    &self.resources,
                );
                let client = async {
                    let result = self.run_client(bindings, &artifacts, Some(&replay)).await;
                    self.report_exit(result).await;
                };
                tokio::join!(client, async {
                    tokio::select! {
                        _ = self.stop.cancelled() => {}
                        _ = service => {}
                    }
                });
            }
            Ok(None) => {
                self.report_exit(self.run_client(bindings, &artifacts, None).await)
                    .await
            }
            Err(e) => self.report_exit(Err(e)).await,
        }
    }

    async fn report_exit(&self, result: Result<LaneExitKind>) {
        let lane = Lane::Adaptive;
        let result = if self.snapshots.borrow().proof_finished_ms.is_some() {
            Ok(LaneExitKind::Completed)
        } else {
            result
        };
        let exit = match result {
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
        let _ = self.sink.event(Event::LaneExited { lane, exit }).await;
    }

    async fn run_client(
        &self,
        bindings: mpsc::Receiver<ModelBinding>,
        artifacts: &ArtifactStore,
        replay: Option<&crate::proof::Replay>,
    ) -> Result<LaneExitKind> {
        tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Ok(LaneExitKind::Cancelled),
            result = self.environment.prepare_python() => result?,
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
        // Closing the report socket must not drop the in-flight pause/interrupt RPCs.
        let result = {
            let session = self.solve(&mut client);
            tokio::pin!(session);
            tokio::select! {
                result = &mut session => result,
                _ = self.check_models(bindings, artifacts, replay) => session.await,
            }
        };
        let cleanup = client.stop().await;
        match result {
            Ok(kind) => {
                cleanup?;
                Ok(kind)
            }
            Err(_) if self.stop.is_cancelled() => Ok(LaneExitKind::Cancelled),
            Err(error) => Err(error),
        }
    }

    async fn solve(&self, client: &mut Client) -> Result<LaneExitKind> {
        let cwd = &self.environment.cwd;
        let prepared = async {
            client.initialize().await?;
            crate::session::write_json(
                &self.paths.adaptive.join("environment.json"),
                &json!({
                    "filesystem": "restricted",
                    "exporter": self.environment.exporter,
                    "network": self.config.settings.adaptive.network,
                    "backend_policy_advisory": self.environment.backend_policy_advisory(),
                    "report_transport": if cfg!(target_os = "linux") { "linux_mailbox_to_unix" } else { "unix" },
                    "allowed_backends": self.environment.allowed_backends,
                    "wheelhouse": self.environment.wheelhouse.is_some(),
                    "wheelhouse_hash": self.environment.wheelhouse.as_ref().map(|wheelhouse| &wheelhouse.hash),
                    "python_environment": self.environment.python_context(Path::to_path_buf),
                }),
            )?;
            let context_path = self.write_context_files()?;
            client
                .request(
                    "thread/start",
                    json!({
                        "cwd": cwd, "permissions": PROFILE, "approvalPolicy": "never",
                        "model": self.config.settings.adaptive.model, "ephemeral": false,
                        "config": {"model_reasoning_effort": self.config.settings.adaptive.effort},
                        "developerInstructions": self.initial_prompt(&context_path),
                    }),
                )
                .await
        };
        let thread = tokio::select! {
            _ = self.stop.cancelled() => return Ok(LaneExitKind::Cancelled),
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
        let mut active_turn = None::<String>;
        let result = async {
            let goal = tokio::select! {
                biased;
                _ = self.stop.cancelled() => return Ok(LaneExitKind::Cancelled),
                response = client.request("thread/goal/set", json!({
                    "threadId": thread_id, "objective": GOAL.trim(), "status": "active", "origin": "user",
                })) => response?,
            };
            ensure!(goal["goal"]["status"] == "active", "Codex did not activate the Adaptive goal");
            let mut feedback_view = self.feedback.clone();
            let mut pending_feedback = None;
            loop {
                if let (Some(turn), Some(feedback)) = (active_turn.as_deref(), pending_feedback.as_ref()) {
                    let response = tokio::select! {
                        biased;
                        _ = self.stop.cancelled() => return Ok(LaneExitKind::Cancelled),
                        response = client.request("turn/steer", json!({
                            "threadId": thread_id, "expectedTurnId": turn, "input": feedback,
                        })) => response,
                    };
                    match response {
                        Ok(_) => pending_feedback = None,
                        Err(error) if turn_changed(&error) => active_turn = None,
                        Err(error) => return Err(error),
                    }
                }
                tokio::select! {
                    biased;
                    _ = self.stop.cancelled() => return Ok(LaneExitKind::Cancelled),
                    changed = feedback_view.changed() => {
                        changed?;
                        let feedback = feedback_view.borrow_and_update().clone();
                        if let Some(feedback) = feedback {
                            let snapshot = self.snapshots.borrow().adaptive_status();
                            let prompt = render_json(
                                FEEDBACK,
                                "{{feedback_json}}",
                                &json!({
                                    "kind": feedback.kind,
                                    "detail": feedback.detail,
                                    "claim_ids": feedback.related_claims,
                                    "revoked_claim_ids": feedback.revoked_claims,
                                    "current_primal": feedback.current_primal,
                                    "current_dual": feedback.current_dual,
                                    "snapshot": snapshot,
                                }),
                            );
                            pending_feedback = Some(text_input(prompt));
                        }
                    }
                    notification = client.next() => self.handle_notification(thread_id, &mut active_turn, notification?).await?,
                }
            }
        }
        .await;
        // Stop native continuation before interrupting any running turn.
        let _ = client
            .request_with_timeout(
                "thread/goal/set",
                json!({"threadId": thread_id, "status": "paused", "origin": "automatic"}),
                Duration::from_millis(400),
            )
            .await;
        while let Some(notification) = client.try_next() {
            let _ = self
                .handle_notification(thread_id, &mut active_turn, notification)
                .await;
        }
        if let Some(turn) = &active_turn {
            let _ = tokio::time::timeout(
                Duration::from_millis(400),
                client.interrupt(thread_id, turn),
            )
            .await;
        }
        result
    }

    // Serial comparisons share the original exact model. The controller ignores a
    // completed revision when a later submission has already replaced it.
    async fn check_models(
        &self,
        mut bindings: mpsc::Receiver<ModelBinding>,
        artifacts: &ArtifactStore,
        replay: Option<&crate::proof::Replay>,
    ) {
        let session_id = self.snapshots.borrow().session_id;
        let model_id = self.snapshots.borrow().model_id;
        let prepare = || {
            self.environment
                .prepare_binding(&self.paths, session_id, &self.stop, &self.resources)
        };
        // Warm only trusted inputs while the agent starts. No workspace file
        // is read until the controller supplies a model-source snapshot.
        let mut ready = Some(prepare().await);
        while let Some(mut binding) = bindings.recv().await {
            let archive = artifacts.path(ArtifactKind::ModelSource, binding.snapshot);
            let worker = match ready.take() {
                Some(worker) => worker,
                None => prepare().await,
            };
            let result: Result<_> = async {
                let detail = worker?.check(&binding, &archive).await?;
                if binding.declaration == "baseModel" {
                    let replay = replay.context("binding requires Lean Replay")?;
                    binding.base_model_hash = Some(
                        replay
                            .binding_identity(
                                &self.paths.bindings,
                                &binding,
                                model_id,
                                &self.resources,
                            )
                            .await?,
                    );
                }
                Ok(detail)
            }
            .await;
            let retry = result.is_err();
            (binding.status, binding.detail) = match result {
                Ok(detail) => (BindingStatus::Passed, detail),
                Err(error) => (
                    BindingStatus::Failed,
                    format!("{error:#}").chars().take(3200).collect(),
                ),
            };
            if self
                .sink
                .event(Event::BindingUpdated { binding })
                .await
                .is_err()
            {
                break;
            }
            if retry && !bindings.is_closed() && !self.stop.is_cancelled() {
                ready = Some(prepare().await);
            }
        }
    }

    async fn handle_notification(
        &self,
        thread: &str,
        active_turn: &mut Option<String>,
        notification: Notification,
    ) -> Result<()> {
        let params = notification.params;
        if params["threadId"].as_str().is_some_and(|id| id != thread) {
            return Ok(());
        }
        match notification.method.as_str() {
            "turn/started" => *active_turn = Some(id(&params, "turn")?.into()),
            "thread/tokenUsage/updated" => {
                let usage = token_usage(&params)?;
                self.sink
                    .event(Event::TokenUsageUpdated {
                        agent: AgentKind::Adaptive,
                        usage,
                    })
                    .await?;
            }
            "turn/completed" => {
                if active_turn.as_deref() == Some(id(&params, "turn")?) {
                    *active_turn = None;
                }
                if params["turn"]["status"] == "failed" {
                    bail!("Codex turn failed: {}", params["turn"]["error"]);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn write_context_files(&self) -> Result<PathBuf> {
        let snapshot = self.snapshots.borrow();
        let root = self.paths.root.as_path();
        let workspace = self.environment.cwd.as_path();
        let root_from_workspace: PathBuf = workspace
            .strip_prefix(root)?
            .components()
            .map(|_| "..")
            .collect();
        let path = |path: &Path| {
            if let Ok(relative) = path.strip_prefix(workspace) {
                return relative.to_path_buf();
            }
            path.strip_prefix(root).map_or_else(
                |_| path.to_path_buf(),
                |relative| root_from_workspace.join(relative),
            )
        };
        let allowed_backends: Vec<_> = self
            .environment
            .allowed_backends
            .iter()
            .map(|backend| {
                let interfaces: Vec<_> = backend
                    .interfaces
                    .iter()
                    .map(|interface| path(Path::new(interface)))
                    .collect();
                json!({"name": backend.name, "interfaces": interfaces})
            })
            .collect();
        let context_json = json!({
            "session_id": snapshot.session_id,
            "agent": "adaptive",
            "lean_api": path(&self.environment.tools_root.join("api/README.md")),
            "binding": {
                "command": "rift model bind --module BaseModel --decl baseModel",
                "library": path(&self.environment.tools_root.join("lean")),
                "status": "rift status --json",
            },
            "finish": "rift proof finish ./olean",
            "model": {
                "id": snapshot.model_id,
                "path": path(&self.paths.model()),
                "metadata_path": path(&self.paths.input.join("model.meta.json")),
                "objective_sense": snapshot.objective_sense,
            },
            "workspace": ".",
            "baseline": {
                "backend": self.config.settings.solver.backend,
                "version": self.baseline_version,
                "log_path": path(&self.paths.input.join("baseline.log")),
            },
            "status": {
                "snapshot_path": path(&self.paths.status()),
                "command": ["rift", "status", "--json"],
            },
            "report": {
                "command_prefix": ["rift", "report"],
                "solution_format": "miplib_sol",
            },
            "backend_policy": self.config.settings.adaptive.backends,
            "allowed_backends": allowed_backends,
            "allowed_tools": self.environment.allowed_tools(),
            "python_environment": self.environment.python_context(path),
            "readable_roots": [path(&self.paths.input), path(&self.environment.tools_root)],
            "network_policy": self.config.settings.adaptive.network,
            "relative_gap": self.config.gap_limit,
        });
        let context_path = self.paths.input.join("context.md");
        let rendered = render_json(CONTEXT, "{{context_json}}", &context_json);
        write_readonly(&context_path, &rendered)?;
        Ok(context_path)
    }

    fn initial_prompt(&self, context_path: &Path) -> String {
        ADAPTIVE.replace("{{context_path}}", &context_path.display().to_string())
    }
}

pub fn freeze_prompts(root: &Path) -> Result<String> {
    let files = [
        ("adaptive.md", ADAPTIVE),
        ("adaptive-goal.md", GOAL),
        ("feedback.md", FEEDBACK),
        ("context.md", CONTEXT),
    ];
    let mut hash = blake3::Hasher::new();
    for (file, prompt) in files {
        hash.update(file.as_bytes());
        hash.update(prompt.as_bytes());
        fs::write(root.join(file), prompt)?;
    }
    // The on-demand reference and templates are part of Adaptive's instructions.
    for (file, contents) in AGENT_API {
        hash.update(file.as_bytes());
        hash.update(contents.as_bytes());
    }
    Ok(hash.finalize().to_hex().to_string())
}

pub fn render_json(template: &str, placeholder: &str, context: &Value) -> String {
    let encoded = serde_json::to_string_pretty(context)
        .expect("serializable context")
        .replace('`', "\\u0060");
    template.replace(placeholder, &encoded)
}

fn write_readonly(path: &Path, content: &str) -> Result<()> {
    fs::write(path, content)?;
    fs::set_permissions(path, Permissions::from_mode(0o400))?;
    Ok(())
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
