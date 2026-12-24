//! A blocked goal and a completed turn are distinct App Server events.
//! The controller schedules retries, this adapter only carries them out.
use super::{Client, Event, EventSink, SolveSnapshot};
use anyhow::{Context, Result, ensure};
use rift_core::{
    EventId,
    state::{AgentGoalStatus, ResumeReason},
};
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

#[derive(Default)]
enum Phase {
    #[default]
    Running,
    Finishing,
    Waiting,
    Starting(Instant),
}

#[derive(Default)]
pub(super) struct Recovery {
    phase: Phase,
    block: u64,
    last_turn: Option<String>,
    turn_open: bool,
    handled: Option<EventId>,
}

impl Recovery {
    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Running)
    }

    pub fn waiting(&self) -> bool {
        matches!(self.phase, Phase::Waiting)
    }

    pub async fn timeout(&self) {
        if let Phase::Starting(deadline) = self.phase {
            tokio::time::sleep_until(deadline).await;
        } else {
            std::future::pending().await
        }
    }

    pub async fn started(&mut self, turn: &str, sink: &EventSink) -> Result<()> {
        if self.last_turn.as_deref() != Some(turn) && !self.running() {
            self.phase = Phase::Running;
            sink.event(Event::AdaptiveResumed { block: self.block })
                .await?;
        }
        self.last_turn = Some(turn.to_owned());
        self.turn_open = true;
        Ok(())
    }

    pub fn completed(&mut self, turn: &str) {
        // A stale turn/steer can clear the steering target before Codex sends
        // turn/completed. Only the matching completion releases this barrier.
        if self.last_turn.as_deref() == Some(turn) {
            self.turn_open = false;
        }
    }

    pub async fn blocked(&mut self, params: &Value, sink: &EventSink) -> Result<()> {
        if !self.running()
            || params["turnId"]
                .as_str()
                .zip(self.last_turn.as_deref())
                .is_some_and(|(turn, last)| turn != last)
        {
            return Ok(());
        }
        self.block += 1;
        self.phase = Phase::Finishing;
        sink.event(Event::AdaptiveBlocked { block: self.block })
            .await
    }

    pub async fn idle(
        &mut self,
        sink: &EventSink,
        barrier: Option<&mpsc::UnboundedSender<u64>>,
    ) -> Result<()> {
        if matches!(self.phase, Phase::Finishing) && !self.turn_open {
            self.phase = Phase::Waiting;
            if let Some(sender) = barrier {
                sender.send(self.block).context("solver service stopped")?;
            } else {
                sink.event(Event::AdaptiveIdle { block: self.block })
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn failed(&mut self, sink: &EventSink, detail: String) -> Result<()> {
        self.phase = Phase::Waiting;
        sink.event(Event::AdaptiveResumeFailed {
            block: self.block,
            detail: detail.chars().take(240).collect(),
        })
        .await
    }

    // Consume a durable command in the snapshot. Intermediate watch updates can
    // be coalesced without losing a wakeup or repeating a failed request.
    pub async fn activate(
        &mut self,
        client: &Client,
        thread: &str,
        view: &mut watch::Receiver<SolveSnapshot>,
    ) -> Result<Option<ResumeReason>> {
        let command = |s: &SolveSnapshot| {
            let goal = s.adaptive.goal.as_ref()?;
            if !s.can_resume_adaptive()
                || goal.blocked_count != self.block
                || goal.status != AgentGoalStatus::Resuming
            {
                return None;
            }
            Some((goal.resume_event?, goal.resume_reason?))
        };
        let Some((id, reason)) = command(&view.borrow_and_update()) else {
            return Ok(None);
        };
        if self.handled == Some(id) {
            return Ok(None);
        }
        self.handled = Some(id);
        let current = client
            .request("thread/goal/get", json!({"threadId": thread}))
            .await?;
        if command(&view.borrow()) != Some((id, reason)) {
            self.handled = None;
            return Ok(None);
        }
        let goal = &current["goal"];
        ensure!(goal["threadId"] == thread, "missing or changed Codex goal");
        match goal["status"].as_str() {
            Some("blocked") => {
                let reply = client
                    .request(
                        "thread/goal/set",
                        json!({
                            "threadId": thread, "status": "active", "origin": "automatic"
                        }),
                    )
                    .await?;
                ensure!(
                    reply["goal"]["threadId"] == thread && reply["goal"]["status"] == "active",
                    "Codex did not resume the blocked goal"
                );
            }
            Some("active") => {} // Codex already resumed. Never start a competing turn.
            _ => anyhow::bail!("Codex goal is no longer blocked ({})", goal["status"]),
        }
        self.phase = Phase::Starting(Instant::now() + crate::agent::codex::REQUEST_TIMEOUT);
        Ok(Some(reason))
    }
}

pub(super) fn prompt(reason: ResumeReason, no_verify: bool) -> Value {
    let update = match reason {
        ResumeReason::FirstBlock => "请重新评估阻碍，尝试其他数学方法、建模方式或求解路线。",
        ResumeReason::BoundsImproved => "Baseline 已改善原问题的界或可行解。",
        ResumeReason::BindingFinished if crate::design::fixed_base() => {
            "固定原模型已直译完成，可直接导入 BaseModel。"
        }
        ResumeReason::BindingFinished => "模型绑定已有结果。",
        ResumeReason::ProofGoal => "已有新的证明目标。",
        ResumeReason::ProofRejected => "证明验收已返回错误，请检查并修复。",
        ResumeReason::ClaimsChanged => "数学报告的有效性有变化。",
    };
    let resume = if no_verify {
        "继续在现有工作区求解并报告进展"
    } else {
        "继续使用现有工作区、模型和求解回执"
    };
    json!({"type":"text","text":format!(
        "任务尚未完成。{update}请查看 rift status --json，{resume}。若确实无法推进，可再次标记 blocked 并说明具体障碍。"
    )})
}
