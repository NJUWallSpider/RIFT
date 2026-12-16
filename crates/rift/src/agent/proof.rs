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
    proof_service::EventView,
    runtime::{EventSink, resources::Role},
    session::SessionPaths,
    verification::Engine,
};
use anyhow::{Result, bail, ensure};
use rift_core::{
    ModelId,
    event::{AgentKind, Event},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::time::Instant;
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
                "{INTERFACES}\n\n## 已安装的 VERIFT Skill 参考资料\n\n{reference}\n\n## 当前会话\n{}\n\n{PROMPT}",
                json!({
                    "source":self.paths.model(),"model_id":self.model,"skill":skill,
                    "mathlib_root_available":self.engine.has_mathlib_root(),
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
            let mut inbox = ControllerInbox::default();
            let mut updates = tokio::task::JoinSet::new();
            let mut poll = tokio::time::interval(Duration::from_secs(2));
            poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let msg = tokio::select! {
                    msg = client.next() => msg?,
                    completed = updates.join_next(), if !updates.is_empty() => {
                        let (active, response) = completed.unwrap()?;
                        match response {
                            Ok(_) => inbox.acknowledge(Instant::now()),
                            Err(error) if turn_changed(&error) => {
                                if turn == active {turn=None}
                            }
                            // No ACK. Keep the same batch for the next delivery.
                            Err(error) if error.is::<tokio::time::error::Elapsed>() => {}
                            Err(error) => return Err(error),
                        }
                        continue;
                    }
                    _ = poll.tick(), if turn.is_some() && updates.is_empty() => {
                        if inbox.delivery.is_none() {
                            let batch = self.service.events(inbox.scanned, EventView::Notifications).await?;
                            if let Some(events) = batch["events"].as_array() {
                                inbox.collect(events, Instant::now());
                            }
                        }
                        if let Some(text) = &inbox.delivery {
                            let active=turn.clone();
                            let response=client.steer(json!({
                                "threadId":tid,"expectedTurnId":active,"input":text_input(text.clone())
                            }));
                            updates.spawn(async move{(active, response.await)});
                        }
                        continue;
                    }
                };
                let params = &msg.params;
                if params["threadId"].as_str().is_some_and(|t| t != tid) {
                    continue;
                }
                if (research.is_some() || params["item"]["type"] == "agentMessage")
                    && let Some(row) = research_entry(&msg.method, params)
                {
                    use std::io::Write;
                    self.sink
                        .proof_updates
                        .research(self.sink.clock.elapsed(), &row);
                    if let Some(log) = &mut research
                        && writeln!(log, "{row}").is_err()
                    {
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

// A steer can interrupt generation. The journal remains available at full
// resolution while routine notifications share a single rate limit.
const NOTICE_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Default)]
struct ControllerInbox {
    scanned: u64,
    acknowledged: u64,
    last_delivery: Option<Instant>,
    latest_bound: Option<Value>,
    handoff: Option<Value>,
    delivery: Option<String>,
}

impl ControllerInbox {
    fn collect(&mut self, events: &[Value], now: Instant) {
        let mut notices = Vec::new();
        for event in events {
            let Some(id) = event["id"].as_u64() else {
                continue;
            };
            self.scanned = id;
            let Some(facts) = event["messages"].as_array().filter(|m| !m.is_empty()) else {
                continue;
            };
            let notice = json!({"event":id,"facts":facts});
            let goal_changed = event["effects"].as_array().into_iter().flatten().any(|e| {
                matches!(
                    e["type"].as_str(),
                    Some("proof_goal_issued" | "proof_goal_invalidated")
                )
            });
            if goal_changed || event["type"] == "proof_checked" {
                notices.push(notice);
            } else if event["type"] == "adaptive_finished" {
                self.handoff = Some(notice);
            } else {
                self.latest_bound = Some(notice);
            }
        }
        if notices.is_empty() {
            if self.latest_bound.is_none() && self.handoff.is_none() {
                self.acknowledged = self.scanned;
                return;
            }
            if self
                .last_delivery
                .is_some_and(|last| now.duration_since(last) < NOTICE_INTERVAL)
            {
                return;
            }
        }
        notices.extend(self.latest_bound.take());
        notices.extend(self.handoff.take());
        notices.sort_by_key(|n| n["event"].as_u64());
        self.delivery = Some(format!(
            "Controller 的更新已汇总至事件 {}。用 `rift-proof events --after {}` 按顺序查看完整记录。\n{}",
            self.scanned,
            self.acknowledged,
            json!(notices)
        ));
    }

    fn acknowledge(&mut self, now: Instant) {
        self.acknowledged = self.scanned;
        self.delivery = None;
        self.last_delivery = Some(now);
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

    fn projected(view: EventView, id: u64, lane: &str, extra: Option<&str>) -> Value {
        let mut effects =
            vec![json!({"type":"bound_submitted","lane":lane,"claim_id":id,"value":"99"})];
        if let Some(kind) = extra {
            effects.push(json!({"type":kind,"goal":{"id":1,"requested":"100"}}));
        }
        let mut event = json!({"id":id, "type":"claim_received", "effects":effects});
        let mut messages = Vec::new();
        view.describe_effects(&event, true, &mut messages);
        event["messages"] = json!(messages);
        event
    }

    #[test]
    fn proof_prompts_stay_compact() {
        assert!(
            PROMPT.len() + GOAL.len() + INTERFACES.len() <= 10 * 1024,
            "Keep the Proof prompts under 10 KiB. Move details to on-demand examples."
        );
    }

    #[test]
    fn proof_brief_and_goal_are_chinese_for_every_session() {
        for text in [PROMPT, GOAL] {
            assert!(text.contains("尽早通过正式核验") && text.contains("无需等待"));
            assert!(text.contains("完整沿用 Adaptive") && text.contains("采用其他方法"));
            assert!(text.contains("编译") && text.contains("重试"));
            assert!(text.contains("`verify`") && !text.contains("rift-proof submit"));
        }
        assert!(GOAL.contains("借助 VERIFT 证明") && GOAL.contains("Controller"));
        assert!(INTERFACES.starts_with("# 会话接口"));
        assert!(
            INTERFACES.contains("session.verify_async(") && INTERFACES.contains("task.resume()")
        );
        for (min, bound, relation) in [(true, "全局下界", ">="), (false, "全局上界", "<=")]
        {
            let event = json!({"effects":[
                {"type":"bound_submitted","lane":"adaptive","claim_id":7,"value":"3/2"},
                {"type":"proof_goal_issued","goal":{"id":2,"requested":"3/2"}},
                {"type":"proof_goal_invalidated","goal":2,"witness":9},
                {"type":"proof_goal_issued","goal":{"id":3,"requested":null}}
            ]});
            let mut messages = Vec::new();
            EventView::Notifications.describe_effects(&event, min, &mut messages);
            assert!(messages[0].contains(&format!("{bound} 3/2")));
            assert!(messages[1].contains(&format!("f(x) {relation} 3/2")));
            assert!(messages[2].contains("反例 C9 已使目标 G2 失效"));
            assert!(messages[3].contains("证明目标 G3") && messages[3].contains("不存在可行解"));
        }
    }

    #[test]
    fn baseline_is_pull_only_even_when_a_goal_shares_the_event() {
        let mut inbox = ControllerInbox::default();
        let now = Instant::now();
        for id in 1..=100 {
            let goal = (id == 50).then_some("proof_goal_issued");
            let journal = projected(EventView::Journal { wait: false }, id, "baseline", goal);
            assert!(
                journal["messages"][0]
                    .as_str()
                    .unwrap()
                    .contains("baseline")
            );
            let event = projected(EventView::Notifications, id, "baseline", goal);
            let at = now + Duration::from_secs(2 * id);
            inbox.collect(&[event], at);
            if goal.is_some() {
                let text = inbox.delivery.as_ref().unwrap();
                assert!(text.contains("证明目标 G1") && !text.contains("baseline"));
                assert!(text.contains("f(x) >= 100"));
                inbox.acknowledge(at);
            } else {
                assert!(inbox.delivery.is_none());
            }
        }
        assert_eq!(inbox.acknowledged, 100);
    }

    #[test]
    fn routine_notifications_share_a_cooldown_and_keep_the_replay_cursor() {
        let mut inbox = ControllerInbox::default();
        let now = Instant::now();
        let bound = |id| projected(EventView::Notifications, id, "adaptive", None);
        inbox.collect(&[bound(1)], now);
        assert!(inbox.delivery.is_some());
        inbox.acknowledge(now);
        for id in 2..=29 {
            inbox.collect(&[bound(id)], now + Duration::from_secs(id));
            assert!(inbox.delivery.is_none());
        }
        inbox.collect(
            &[json!({"id":30,"type":"adaptive_finished","messages":["handoff"]})],
            now + Duration::from_secs(29),
        );
        assert!(inbox.delivery.is_none());
        inbox.collect(&[], now + NOTICE_INTERVAL);
        let text = inbox.delivery.as_ref().unwrap();
        assert!(
            text.contains("events --after 1`")
                && text.contains("C29。")
                && text.contains("handoff")
        );
        assert_eq!(inbox.acknowledged, 1);
        inbox.acknowledge(now + NOTICE_INTERVAL);
        assert_eq!(inbox.acknowledged, 30);
    }

    #[test]
    fn goals_invalidations_and_results_bypass_the_cooldown() {
        let mut inbox = ControllerInbox::default();
        let now = Instant::now();
        inbox.collect(
            &[projected(EventView::Notifications, 1, "adaptive", None)],
            now,
        );
        inbox.acknowledge(now);
        for (id, kind) in [(2, "proof_goal_issued"), (3, "proof_goal_invalidated")] {
            inbox.collect(
                &[projected(
                    EventView::Notifications,
                    id,
                    "adaptive",
                    Some(kind),
                )],
                now,
            );
            assert!(inbox.delivery.is_some());
            inbox.acknowledge(now);
        }
        inbox.collect(
            &[json!({"id":4,"type":"proof_checked","messages":["verification result"]})],
            now,
        );
        assert!(inbox.delivery.unwrap().contains("verification result"));
    }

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
