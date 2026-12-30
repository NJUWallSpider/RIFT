//! Two local lines explain the current wait. No Observer or model call is required.
use super::{
    super::{
        app::{self, ImportStage},
        feed::first_line,
    },
    Ctx, format, proof,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::{
    proof::ProofStatus,
    state::{AgentGoalStatus, LaneStatus, SessionPhase},
};
use unicode_width::UnicodeWidthStr;

pub(super) fn import(cx: &Ctx<'_>) -> Option<String> {
    if cx.state.phase != SessionPhase::Running {
        return None;
    }
    let task = cx.app.feeds.import.as_ref()?;
    let stage = match task.stage {
        ImportStage::Queued => cx.t("Queued", "排队中"),
        ImportStage::Building => cx.t("Building", "正在构建"),
    };
    Some(format!(
        "{} · {} · {}",
        stage,
        cx.t("on the clock", "计入求解时间"),
        task.module
    ))
}

fn blocked(cx: &Ctx<'_>) -> Option<String> {
    if cx.state.adaptive.status != LaneStatus::Running {
        return None;
    }
    let goal = cx.state.adaptive.goal.as_ref()?;
    let waiting = match goal.status {
        AgentGoalStatus::Active => return None,
        AgentGoalStatus::Blocked => cx.t("Waiting for new evidence", "等待新线索"),
        AgentGoalStatus::Resuming => cx.t("Resume requested", "已请求恢复"),
    };
    let mut text = format!(
        "{} · {}",
        format::clock(goal.blocked_since_ms.unwrap_or(goal.updated_at_ms)),
        waiting
    );
    if cx.state.baseline.status == LaneStatus::Running {
        text.push_str(cx.t(" · Baseline running", " · 基线仍在运行"));
    }
    Some(text)
}

fn goal_progress(cx: &Ctx<'_>, compact: bool) -> Option<String> {
    let proof = &cx.state.proof;
    let id = proof.id()?;
    let progress = &cx.app.feeds.timeline.goal;
    let mut text = format!("G{id}");
    if progress.id == id {
        let since = match proof.status {
            ProofStatus::Replaying => progress.submitted_ms,
            ProofStatus::AwaitingProof => progress.ready_ms,
            _ => progress.published_ms,
        };
        if let Some(ms) = since {
            let age = format::clock(cx.elapsed.saturating_sub(ms));
            let stage = match proof.status {
                ProofStatus::AwaitingProof => {
                    cx.t(if compact { "wait" } else { "waiting" }, "已等")
                }
                ProofStatus::Replaying => cx.t("checking", "核验中"),
                _ => cx.t("elapsed", "已用"),
            };
            text = format!("{text} · {stage} {age}");
            if !compact {
                text = format!("{}  {text}", format::clock(ms));
            }
        }
    }
    if let Some(error) = &proof.last_error {
        text.push_str(" · ");
        text.push_str(&first_line(error, 240));
        return Some(text);
    }
    if proof.snapshot.is_some() {
        text.push_str(cx.t(" · submitted", " · 已提交"));
    } else if proof.status == ProofStatus::AwaitingProof {
        text.push_str(cx.t(" · no submission", " · 待提交"));
    }
    if !compact && let Some(b) = &cx.state.binding {
        text.push_str(&format!(
            " · {} #{} {}",
            cx.t("binding", "模型绑定"),
            b.revision,
            cx.app.lang.binding(b.status)
        ));
    }
    Some(text)
}

fn search(cx: &Ctx<'_>, compact: bool) -> String {
    let changes = [
        (app::PRIMAL, cx.t("Best solution updated", "最佳解更新")),
        (
            app::BASELINE_DUAL,
            cx.t("Baseline bound updated", "基线界更新"),
        ),
        (
            app::ADAPTIVE_DUAL,
            cx.t("Agent report updated", "Agent 报告更新"),
        ),
    ];
    let latest = changes
        .into_iter()
        .filter_map(|(series, label)| app::last_change(cx.points, series).map(|ms| (ms, label)))
        .max_by_key(|(ms, _)| *ms);
    if let Some((ms, label)) = latest {
        let elapsed = cx.elapsed.saturating_sub(ms);
        let age = if elapsed < 1_000 {
            cx.t("just now", "刚刚").to_string()
        } else {
            format!("{} {}", format::clock(elapsed), cx.t("ago", "前"))
        };
        if compact {
            return format!("{label} · {age}");
        }
        return format!("{}  {label} · {age}", format::clock(ms));
    }
    if let Some(b) = &cx.state.binding {
        if b.detail.is_empty() {
            return cx
                .t("Searching for a better solution", "正在搜索更优解")
                .into();
        }
        return format!(
            "{} #{} {} · {}",
            cx.t("Model binding", "模型绑定"),
            b.revision,
            cx.app.lang.binding(b.status),
            first_line(&b.detail, 120)
        );
    }
    if compact {
        return format!(
            "{} · {}",
            cx.t("Waiting for first report", "等待首份报告"),
            format::clock(cx.spent())
        );
    }
    format!(
        "{} · {}",
        cx.t(
            "Waiting for a bound or checked solution",
            "等待首个界或已检查的解"
        ),
        format::clock(cx.spent())
    )
}

fn reason(cx: &Ctx<'_>, compact: bool) -> String {
    if cx.state.termination.is_some() {
        if cx.state.proof_finished_ms.is_some()
            && let Some(r) = &cx.state.proof.replay
        {
            if compact {
                return format!("{} ms", r.total_ms);
            }
            return format!(
                "{} ms · {} {}",
                r.total_ms,
                cx.t("solver premises", "求解器前提"),
                r.solver_premise_count
            );
        }
        return String::new();
    }
    if cx.state.no_verify {
        return cx.t("MIPLIB checks on", "MIPLIB 候选解检查开启").into();
    }
    if let Some(goal) = proof::goal(cx) {
        if !compact && let Some(report) = cx.bounds.provisional {
            return format!(
                "{} {} · {}",
                cx.t("Agent claim", "Agent 报告"),
                format::value(report.dual.get()),
                goal
            );
        }
        return goal;
    }
    if let Some(err) = &cx.state.proof.last_error {
        return first_line(err, 110);
    }
    if let Some(b) = &cx.state.binding {
        let detail = if b.status == rift_core::event::BindingStatus::Failed && !b.detail.is_empty()
        {
            first_line(&b.detail, 120)
        } else {
            b.declaration.clone()
        };
        return format!("#{} · {}", b.revision, detail);
    }
    String::new()
}

fn activity(cx: &Ctx<'_>, compact: bool) -> String {
    if cx.state.termination.is_some() {
        return if cx.app.replay.is_some() {
            cx.t(
                "Recorded decision · Q to exit",
                "回放已记录终止判定 · Q 退出",
            )
            .into()
        } else if cx.app.interaction != super::Interaction::Saved {
            cx.t("Saving results…", "正在保存结果…").into()
        } else {
            cx.t(
                "Saved · Q to see the result summary",
                "已保存 · 按 Q 查看结果摘要",
            )
            .into()
        };
    }
    if let Some(phase) = import(cx).or_else(|| blocked(cx)) {
        return phase;
    }
    if cx.state.pending_verifications > 0 {
        return format!(
            "MIPLIB · {} {}",
            cx.t("checking candidates", "正在检查候选解"),
            cx.state.pending_verifications
        );
    }
    goal_progress(cx, compact).unwrap_or_else(|| search(cx, compact))
}

pub fn draw(f: &mut Frame<'_>, a: Rect, cx: &Ctx<'_>) {
    let (mut status, mut color) = proof::decision(cx);
    if cx.state.termination.is_none()
        && cx.state.proof.status == ProofStatus::Idle
        && !cx.state.no_verify
        && cx.state.binding.is_none()
        && cx.state.adaptive.dual.is_none()
        && cx.state.adaptive.conclusion.is_none()
    {
        status = cx.t("Searching · no proof", "搜索中 · 暂无证明");
        color = cx.p.foreground;
    }
    let compact = a.width < 60;
    let info = reason(cx, compact);
    let mut line = vec![Span::styled(
        status,
        Style::new().fg(color).add_modifier(Modifier::BOLD),
    )];
    if !info.is_empty() {
        let room = (a.width as usize).saturating_sub(status.width() + 2);
        let info = format::clipped(&info, room);
        line.push(Span::styled(format!("  {info}"), cx.fg()));
    }
    f.render_widget(Paragraph::new(Line::from(line)), Rect { height: 1, ..a });
    let badge = if compact {
        " 5 "
    } else {
        cx.t(" 5 Details ", " 5 详情 ")
    };
    let (w, y) = (badge.width() as u16, a.y + 1);
    f.render_widget(
        Paragraph::new(Line::styled(
            badge,
            Style::new().bg(cx.p.surface).fg(cx.p.binding),
        )),
        Rect::new(a.right() - w, y, w, 1),
    );
    let info = format::clipped(
        &activity(cx, compact),
        a.width.saturating_sub(w + 1) as usize,
    );
    f.render_widget(
        Paragraph::new(Line::styled(info, cx.muted())),
        Rect::new(a.x, y, a.width.saturating_sub(w + 1), 1),
    );
}
