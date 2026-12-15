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
            let mut research = if self.config.settings.observer.enabled {
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(self.paths.proof_research())
                    .ok()
            } else {
                None
            };
            // Replay repeated and non-improving submissions in cursor order.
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
                if let Some(log) = &mut research
                    && let Some(row) = research_entry(&msg.method, params)
                {
                    use std::io::Write;
                    if writeln!(log, "{row}").is_err() {
                        research = None;
                    }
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

/// Keep prompts, hidden reasoning, provider metadata and raw RPC frames out
/// of the Observer's research log. Only project visible work on this thread.
fn research_entry(method: &str, params: &serde_json::Value) -> Option<serde_json::Value> {
    if !matches!(method, "item/started" | "item/completed") {
        return None;
    }
    let item = &params["item"];
    let kind = item["type"].as_str()?;
    let mut entry = json!({"type":method,"kind":kind});
    let fields: &[&str] = match kind {
        "agentMessage" if method == "item/completed" => &["text"],
        "commandExecution" => &["command", "aggregatedOutput"],
        "fileChange" => {
            entry["paths"] = json!(
                item["changes"]
                    .as_array()?
                    .iter()
                    .filter_map(|change| change["path"].as_str())
                    .take(32)
                    .collect::<Vec<_>>()
            );
            &[]
        }
        _ => return None,
    };
    for &key in fields {
        if let Some(text) = item[key].as_str() {
            let text = super::public_text(text);
            let start = text.ceil_char_boundary(text.len().saturating_sub(4096));
            entry[key] = json!(&text[start..]);
        }
    }
    if let Some(code) = item["exitCode"].as_i64() {
        entry["exit_code"] = json!(code);
    }
    Some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn research_log_only_contains_visible_work_and_bounded_output() {
        for kind in ["userMessage", "reasoning", "developerMessage"] {
            assert!(
                research_entry(
                    "item/completed",
                    &json!({"item":{"type":kind,"text":"private"}})
                )
                .is_none()
            );
        }
        let message = json!({"item":{"type":"agentMessage","text":"A new lemma\nAuthorization: test","extra":"private"}});
        let row = research_entry("item/completed", &message).unwrap();
        assert_eq!(
            row,
            json!({"type":"item/completed","kind":"agentMessage","text":"A new lemma"})
        );
        let command = json!({"item":{"type":"commandExecution","command":"lean Solution.lean","exitCode":1,
            "aggregatedOutput":format!("{}\npassword=hide\nerror", "中".repeat(3000))}});
        let row = research_entry("item/completed", &command).unwrap();
        let tail = row["aggregatedOutput"].as_str().unwrap();
        assert!(tail.len() <= 4096 && tail.ends_with("error") && !tail.contains("hide"));
        assert_eq!(row["exit_code"], 1);
    }
}
