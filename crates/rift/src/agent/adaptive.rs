use super::{
    auth::Installation,
    codex::{Client, Notification, RpcError},
    environment::{Environment, HIGHS_SOURCE_INTERFACE, PROFILE},
    peer,
};
use crate::{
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
    event::{AgentKind, Event, FinishAgent, Lane, LaneExit, LaneExitKind, TokenUsage},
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
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

const ADAPTIVE: &str = include_str!("../../../../prompts/adaptive.md");
const GOAL: &str = include_str!("../../../../prompts/adaptive-goal.md");
const PROOF: &str = include_str!("../../../../prompts/proof.md");
const PROOF_GOAL: &str = include_str!("../../../../prompts/proof-goal.md");
const ENVIRONMENT: &str = include_str!("../../../../prompts/environment.md");
const HIGHS_SOURCE: &str = include_str!("../../../../prompts/highs-source.md");
const CONTEXT: &str = include_str!("../../../../prompts/context.md");
const FEEDBACK: &str = include_str!("../../../../prompts/feedback.md");

#[derive(Clone)]
pub struct Adaptive {
    pub agent: FinishAgent,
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
    pub async fn run(mut self) {
        let lane = Lane::Adaptive;
        if self.sink.event(Event::LaneStarted { lane }).await.is_err() {
            return;
        }
        let result = self.run_pair().await;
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

    fn dir(&self) -> &Path {
        match self.agent {
            FinishAgent::Solve => &self.paths.adaptive,
            FinishAgent::Proof => &self.paths.proof,
        }
    }

    async fn run_pair(&mut self) -> Result<LaneExitKind> {
        self.environment
            .prepare_lean(&self.paths, self.config.budget.threads)?;
        peer::prepare(&self.paths)?;
        tokio::select! {
            _ = self.stop.cancelled() => return Ok(LaneExitKind::Cancelled),
            result = self.environment.prepare_python() => result?,
        }
        let mut proof = self.clone();
        proof.agent = FinishAgent::Proof;
        proof.environment = self.environment.for_proof(&self.paths)?;
        let mirror = peer::follow(
            self.paths.clone(),
            self.snapshots.clone(),
            self.stop.clone(),
        );
        let stop = self.stop.clone();
        let (solve, proof, sync) = tokio::join!(self.run_member(), proof.run_member(), async {
            let result = mirror.await;
            stop.cancel();
            result
        });
        sync?;
        solve?;
        proof?;
        Ok(if self.snapshots.borrow().finishes.complete() {
            LaneExitKind::Completed
        } else {
            LaneExitKind::Cancelled
        })
    }

    async fn run_member(&mut self) -> Result<LaneExitKind> {
        let result = self.run_session().await;
        // A session may disconnect after its own command. Keep its peer
        // running and the published workspace available until both finish.
        let finishes = self.snapshots.borrow().finishes;
        let reported = match self.agent {
            FinishAgent::Solve => finishes.solve_ms,
            FinishAgent::Proof => finishes.proof_ms,
        };
        if reported.is_some() {
            return Ok(LaneExitKind::Completed);
        }
        self.stop.cancel();
        result.with_context(|| format!("{:?} agent", self.agent))
    }

    async fn run_session(&mut self) -> Result<LaneExitKind> {
        if self.stop.is_cancelled() {
            return Ok(LaneExitKind::Cancelled);
        }
        let command = self.environment.command(&self.install)?;
        let mut client = Client::start(
            command,
            &self.dir().join("transcript.jsonl"),
            &self.dir().join("stderr.log"),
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
            Err(_) if self.stop.is_cancelled() => Ok(LaneExitKind::Cancelled),
            Err(error) => Err(error),
        }
    }

    async fn solve(&mut self, client: &mut Client) -> Result<LaneExitKind> {
        let cwd = &self.environment.cwd;
        let prepared = async {
            client.initialize().await?;
            crate::session::write_json(
                &self.dir().join("environment.json"),
                &json!({
                    "filesystem": "restricted",
                    "network": self.config.settings.adaptive.network,
                    "backend_policy_advisory": self.environment.backend_policy_advisory(),
                    "report_transport": if cfg!(target_os = "linux") { "linux_mailbox_to_unix" } else { "unix" },
                    "allowed_backends": self.environment.allowed_backends,
                    "wheelhouse": self.environment.wheelhouse.is_some(),
                    "wheelhouse_hash": self.environment.wheelhouse.as_ref().map(|wheelhouse| &wheelhouse.hash),
                    "python_environment": self.environment.python_context(Path::to_path_buf),
                    "highs_source_hash": self.environment.highs_source.as_ref().map(|source| &source.hash),
                    "highs_source_version": self.environment.highs_source.as_ref().and_then(|source| source.version.as_ref()),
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
        let (selected, objective) = match self.agent {
            FinishAgent::Solve => (
                Event::AdaptiveModelSelected {
                    model: model.into(),
                },
                GOAL,
            ),
            FinishAgent::Proof => (
                Event::ProofModelSelected {
                    model: model.into(),
                },
                PROOF_GOAL,
            ),
        };
        self.sink.event(selected).await?;
        let mut active_turn = None::<String>;
        let result = async {
            let goal = tokio::select! {
                biased;
                _ = self.stop.cancelled() => return Ok(LaneExitKind::Cancelled),
                response = client.request("thread/goal/set", json!({
                    "threadId": thread_id, "objective": objective.trim(), "status": "active", "origin": "user",
                })) => response?,
            };
            ensure!(goal["goal"]["status"] == "active", "Codex did not activate the Adaptive goal");
            let checks = self.check_expansions(client);
            tokio::pin!(checks);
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
                    result = &mut checks, if self.agent == FinishAgent::Proof => return result,
                    changed = feedback_view.changed(), if self.agent == FinishAgent::Solve => {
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

    // Advisory feedback to Agent 2, never a gate on the finish commands.
    async fn check_expansions(&self, client: &Client) -> Result<LaneExitKind> {
        let work = &self.environment.cwd;
        let mut last = 0u64;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let Ok(ready) = tokio::fs::read_to_string(work.join("expand.ready")).await else {
                continue;
            };
            let Ok(n) = ready.trim().parse::<u64>() else {
                continue;
            };
            if n <= last {
                continue;
            }
            last = n;
            let res = async {
                let reference = self.environment.tools_root.join("original.tsv");
                if !reference.exists() {
                    let source = self.paths.model();
                    let stop = self.stop.clone();
                    tokio::task::spawn_blocking(move || {
                        let mut exact = rift_core::miplib::SolutionChecker::new(&source)?
                            .sparse(|| stop.is_cancelled())?;
                        crate::session::atomic_write(&reference, |file| {
                            std::io::copy(&mut exact, file).map(|_| ())
                        })
                    })
                    .await??;
                }
                self.environment.check_expand(client, n).await
            }
            .await;
            let reply =
                res.unwrap_or_else(|e| format!("FAIL. {e:#}\n请修正后更新 expand.ready 再送检。"));
            crate::session::atomic_write(&work.join(format!("expand-check-{n}.txt")), |file| {
                use std::io::Write;
                writeln!(file, "{reply}")
            })?;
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
                        agent: match self.agent {
                            FinishAgent::Solve => AgentKind::Adaptive,
                            FinishAgent::Proof => AgentKind::Proof,
                        },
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
                    .filter(|interface| interface.as_str() != HIGHS_SOURCE_INTERFACE)
                    .map(|interface| path(Path::new(interface)))
                    .collect();
                json!({"name": backend.name, "interfaces": interfaces})
            })
            .collect();
        let context_json = json!({
            "session_id": snapshot.session_id,
            "agent": self.agent,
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
                "supported_claims": ["solution", "bound", "infeasible", "unbounded", "retract"],
                "evidence_option": "--evidence",
                "usage": {
                    "solution": "solution <file>",
                    "bound": "bound --value <value> --evidence <file>",
                    "infeasible": "infeasible --evidence <file>",
                    "unbounded": "unbounded --evidence <file>",
                    "retract": "retract --claim-id <claim-id>",
                },
            },
            "backend_policy": self.config.settings.adaptive.backends,
            "allowed_backends": allowed_backends,
            "allowed_tools": self.environment.allowed_tools(),
            "python_environment": self.environment.python_context(path),
            "readable_roots": [path(&self.paths.input), path(&self.environment.tools_root)],
            "network_policy": self.config.settings.adaptive.network,
            "highs_source": self.environment.highs_source.as_ref().map(|source| json!({
                "path": path(&source.path),
                "version": source.version,
            })),
            "relative_gap": self.config.gap_limit,
        });
        let context_path = self.paths.input.join(match self.agent {
            FinishAgent::Solve => "context.md",
            FinishAgent::Proof => "proof-context.md",
        });
        let rendered = render_json(CONTEXT, "{{context_json}}", &context_json);
        write_readonly(&context_path, &rendered)?;
        Ok(context_path)
    }

    fn initial_prompt(&self, context_path: &Path) -> String {
        let template = match self.agent {
            FinishAgent::Solve => ADAPTIVE,
            FinishAgent::Proof => PROOF,
        };
        let mut prompt = template.replace("{{context_path}}", &context_path.display().to_string());
        prompt.push_str("\n\n");
        prompt.push_str(ENVIRONMENT);
        if self.environment.highs_source.is_some() {
            prompt.push_str("\n\n");
            prompt.push_str(HIGHS_SOURCE);
        }
        prompt
    }
}

pub fn freeze_prompts(root: &Path, agent: FinishAgent) -> Result<String> {
    let mut files = match agent {
        FinishAgent::Solve => vec![
            ("adaptive.md", ADAPTIVE),
            ("adaptive-goal.md", GOAL),
            ("highs-source.md", HIGHS_SOURCE),
            ("feedback.md", FEEDBACK),
        ],
        FinishAgent::Proof => vec![("proof.md", PROOF), ("proof-goal.md", PROOF_GOAL)],
    };
    files.extend([("environment.md", ENVIRONMENT), ("context.md", CONTEXT)]);
    let mut hash = blake3::Hasher::new();
    for (file, prompt) in files {
        hash.update(file.as_bytes());
        hash.update(prompt.as_bytes());
        fs::write(root.join(file), prompt)?;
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
