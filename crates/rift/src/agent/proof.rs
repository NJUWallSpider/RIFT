//! Separate Codex thread and filesystem capability. The verifier service is
//! owned by the solve, independently of this conversation.
use super::{
    adaptive::{id, text_input, token_usage, turn_changed},
    auth::Installation,
    codex::Client,
    environment::{Environment, PROFILE},
};
use crate::{
    config::SolveConfig,
    runtime::{EventSink, resources::Role},
    session::SessionPaths,
    verification::Engine,
};
use anyhow::{Result, bail, ensure};
use rift_core::{
    ModelId,
    event::{AgentKind, Event},
};
use serde_json::json;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

const PROMPT: &str = include_str!("../../../../prompts/proof.md");
const INTERFACES: &str = include_str!("../../../../prompts/proof-session.md");
const GOAL: &str = include_str!("../../../../prompts/proof-goal.md");

pub struct Proof {
    pub install: Installation,
    pub paths: SessionPaths,
    pub private: SessionPaths,
    pub config: Arc<SolveConfig>,
    pub engine: Engine,
    pub service: Arc<crate::proof_service::Service>,
    pub uv: PathBuf,
    pub socket: PathBuf,
    pub model: ModelId,
    pub sink: EventSink,
    pub stop: CancellationToken,
}
impl Proof {
    pub async fn run(self) {
        let result = self.conversation().await;
        let detail = result.err().map(|e| format!("{e:#}"));
        if let Some(e) = &detail {
            eprintln!("proof agent: {e}")
        }
        let _ = self.sink.event(Event::ProofExited { detail }).await;
    }
    async fn conversation(&self) -> Result<()> {
        let private = self.private.clone();
        let paths = self.paths.clone();
        let config = self.config.clone();
        let model = self.model;
        let engine = self.engine.clone();
        let uv = self.uv.clone();
        let socket = self.socket.clone();
        let stop = self.stop.clone();
        let env = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut env = Environment::adaptive(&private, &config, model, &socket, &uv, &stop)?;
            env.proof_access(&paths, &engine)?;
            Ok(env)
        })
        .await??;
        if self.stop.is_cancelled() {
            return Ok(());
        }
        let root = &self.private.root;
        let mut client = Client::start(
            env.command(&self.install)?,
            &root.join("transcript.jsonl"),
            &root.join("stderr.log"),
            &self.engine.resources,
            Role::Proof,
        )
        .await?;
        let mut thread = None;
        let mut turn = None;
        let work = async {
            client.initialize().await?;
            env.prepare_python().await?;
            if env.wheelhouse.is_some() {
                env.link_verift()?;
            }
            let skill = env.tools_root.join("skills/verift/SKILL.md");
            let guide = std::fs::read_to_string(&skill)?;
            // The unmodified reference remains readable on disk. The session
            // supplies its own mathematical objective and method-neutral brief.
            let reference = guide.replace("优先尝试精确复核。", "");
            let prompt = format!(
                "{INTERFACES}\n\n## Installed VERIFT skill reference\n\n{reference}\n\n## Live session\n{}\n\n{PROMPT}",
                json!({
                    "source":self.paths.model(),"model_id":self.model,"skill":skill,
                    "skill_sha256":crate::verification::digest(guide.as_bytes()),"adaptive_workspace":self.paths.workspace,
                    "history":self.paths.root.join("public/adaptive.jsonl"),"artifacts":self.paths.artifacts,
                    "relative_gap":self.config.settings.solver.gap_text.clone().unwrap_or_else(||self.config.gap_limit.get().to_string()),
                    "verification":self.engine.settings,"backends":env.allowed_backends,"network":self.config.settings.adaptive.network
                })
            );
            std::fs::write(root.join("instructions.md"), &prompt)?;
            std::fs::write(root.join("goal.md"), GOAL)?;
            let reply=client.request("thread/start",json!({
                "cwd":self.private.workspace,"permissions":PROFILE,"approvalPolicy":"never",
                "model":self.config.settings.proof.model.as_ref().or(self.config.settings.adaptive.model.as_ref()),
                "ephemeral":false,"config":{"model_reasoning_effort":self.config.settings.proof.effort},
                "developerInstructions":prompt
            })).await?;
            let tid = id(&reply, "thread")?;
            thread = Some(tid.to_owned());
            let goal=client.request("thread/goal/set",json!({"threadId":tid,"objective":GOAL.trim(),"status":"active","origin":"user"})).await?;
            ensure!(goal["goal"]["status"] == "active", "inactive proof goal");
            // A cursor, rather than the most recent snapshot, also delivers
            // repeated and non-improving submissions. No new turn is started.
            let mut cursor = 0;
            let mut updates = tokio::task::JoinSet::new();
            let mut poll = tokio::time::interval(Duration::from_secs(2));
            poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let msg = tokio::select! {
                    msg = client.next() => msg?,
                    completed = updates.join_next(), if !updates.is_empty() => {
                        let (last, active, response) = completed.unwrap()?;
                        match response {
                            Ok(_) => cursor = last,
                            Err(error) if turn_changed(&error) => {
                                if turn == active {turn=None}
                            }
                            // No ACK. Retain the cursor and replay the same ordered facts.
                            Err(error) if error.is::<tokio::time::error::Elapsed>() => {}
                            Err(error) => return Err(error),
                        }
                        continue;
                    }
                    _ = poll.tick(), if turn.is_some() && updates.is_empty() => {
                        let batch = self.service.events(cursor, false).await?;
                        let Some(events) = batch["events"].as_array() else { continue };
                        let Some(last) = events.last().and_then(|e| e["id"].as_u64()) else { continue };
                        let notices: Vec<_> = events.iter().filter_map(|e| {
                            e["messages"].as_array().map(|m| json!({"event":e["id"],"facts":m}))
                        }).collect();
                        if !notices.is_empty() {
                            let text = format!("Controller updates through event {last}. Full records are available via rift-proof events --after {cursor}.\n{}",json!(notices));
                            let active=turn.clone();
                            let response=client.steer(json!({
                                "threadId":tid,"expectedTurnId":active,"input":text_input(text)
                            }));
                            updates.spawn(async move{(last, active, response.await)});
                        } else {cursor=last;}
                        continue;
                    }
                };
                let params = &msg.params;
                if params["threadId"].as_str().is_some_and(|t| t != tid) {
                    continue;
                }
                match msg.method.as_str() {
                    "turn/started" => turn = Some(id(params, "turn")?.to_owned()),
                    "turn/completed" => {
                        if turn.as_deref() == Some(id(params, "turn")?) {
                            turn = None;
                        }
                        if params["turn"]["status"] == "failed" {
                            bail!("proof turn failed")
                        }
                    }
                    "thread/tokenUsage/updated" => {
                        self.sink
                            .event(Event::TokenUsageUpdated {
                                agent: AgentKind::Proof,
                                usage: token_usage(params)?,
                            })
                            .await?
                    }
                    "thread/goal/updated" if params["goal"]["status"] == "complete" => {
                        return Ok(());
                    }
                    _ => {}
                }
            }
        };
        let result = tokio::select! {biased; _=self.stop.cancelled()=>Ok(()), r=work=>r};
        if let Some(tid) = thread {
            let _ = client
                .request_with_timeout(
                    "thread/goal/set",
                    json!({"threadId":tid,"status":"paused","origin":"automatic"}),
                    Duration::from_millis(400),
                )
                .await;
            if let Some(turn) = turn {
                let _ =
                    tokio::time::timeout(Duration::from_millis(400), client.interrupt(&tid, &turn))
                        .await;
            }
        }
        client.stop().await?;
        result
    }
}
