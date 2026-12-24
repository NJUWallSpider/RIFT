//! Baseline, Adaptive and exact model binding.

use super::{
    super::{
        app::{ADAPTIVE_DUAL, ADAPTIVE_PRIMAL, BASELINE_DUAL, BASELINE_PRIMAL, last_change},
        feed::{Mark, Who},
    },
    Ctx, format,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::{
    event::{BindingStatus, Lane},
    proof::ProofStatus,
    state::{AgentGoalStatus, LaneState, LaneStatus},
};
use unicode_width::UnicodeWidthStr;

pub fn cards(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, columns: bool) {
    let area = if columns {
        let [solvers, seam, model] = Layout::horizontal([
            Constraint::Fill(2),
            Constraint::Length(5),
            Constraint::Fill(1),
        ])
        .areas(area);
        draw_seam(frame, seam, cx);
        binding(frame, model, cx);
        solvers
    } else {
        area
    };
    let [old, seam, new] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(5),
        Constraint::Fill(1),
    ])
    .areas(area);
    card(frame, inset(old), cx, Lane::Baseline);
    draw_seam(frame, seam, cx);
    card(frame, inset(new), cx, Lane::Adaptive);
}

fn inset(area: Rect) -> Rect {
    Rect::new(
        area.x + 1,
        area.y,
        area.width.saturating_sub(1),
        area.height,
    )
}

fn draw_seam(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    // A slash that drifts right as it descends, broken once, like the mark.
    let lines: Vec<Line> = (0..area.height)
        .map(|row| {
            let offset = (row as usize).min(area.width.saturating_sub(1) as usize);
            let glyph = if row == area.height / 2 { "╲" } else { "╱" };
            Line::from(vec![
                Span::raw(" ".repeat(offset.saturating_sub(row as usize / 2))),
                Span::styled(
                    glyph,
                    Style::new().fg(cx.p.rift).add_modifier(Modifier::BOLD),
                ),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn lane_state<'a>(cx: &'a Ctx<'_>, lane: Lane) -> &'a LaneState {
    match lane {
        Lane::Baseline => &cx.state.baseline,
        Lane::Adaptive => &cx.state.adaptive,
    }
}

fn status_color(cx: &Ctx<'_>, status: LaneStatus, accent: Color) -> Color {
    match status {
        LaneStatus::Running => accent,
        LaneStatus::Starting => cx.p.muted,
        LaneStatus::Completed => cx.p.ok,
        LaneStatus::Cancelled => cx.p.faint,
        LaneStatus::Failed => cx.p.error,
        LaneStatus::ResourceLimited => cx.p.warning,
    }
}

fn lane_label(cx: &Ctx<'_>, state: &LaneState, accent: Color) -> (&'static str, Color) {
    if state.status == LaneStatus::Running
        && let Some(goal) = &state.goal
    {
        match goal.status {
            AgentGoalStatus::Blocked => return (cx.t("blocked", "阻塞中"), cx.p.warning),
            AgentGoalStatus::Resuming => return (cx.t("resuming", "恢复中"), cx.p.binding),
            AgentGoalStatus::Active => {}
        }
    }
    (
        cx.app.lang.lane_status(state.status),
        status_color(cx, state.status, accent),
    )
}

pub(super) fn recovery_line(cx: &Ctx<'_>, compact: bool) -> Option<Line<'static>> {
    let goal = cx.state.adaptive.goal.as_ref()?;
    let mut spans = vec![];
    if let Some(start) = goal.blocked_since_ms {
        let end = cx
            .state
            .termination
            .as_ref()
            .map_or(cx.elapsed, |t| t.elapsed_ms);
        let duration = format::clock(end.saturating_sub(start));
        let label = if compact {
            ""
        } else {
            cx.t("blocked ", "已阻塞 ")
        };
        spans.push(Span::styled(
            format!("{label}{duration}  "),
            Style::new().fg(cx.p.warning),
        ));
    }
    let count = goal.resume_count;
    spans.push(Span::styled(
        if compact {
            format!("↻ {count}")
        } else {
            format!("{} {count}{}", cx.t("resumes", "已恢复"), cx.t("", " 次"))
        },
        cx.muted(),
    ));
    if !compact && goal.blocked_since_ms.is_none() {
        spans.push(Span::styled(
            format!(
                "  ·  {} {}{}",
                cx.t("blocks", "阻塞"),
                goal.blocked_count,
                cx.t("", " 次")
            ),
            cx.muted(),
        ));
    }
    Some(Line::from(spans))
}

fn proof_label(cx: &Ctx<'_>) -> &'static str {
    if cx.state.no_verify {
        return cx.t("solve only", "仅求解");
    }
    match cx.state.proof.status {
        ProofStatus::Idle => cx.t("solve + prove", "求解与证明"),
        ProofStatus::Preparing => cx.t("preparing goal", "生成证明目标"),
        ProofStatus::AwaitingProof => cx.t("awaiting proof", "等待证明"),
        ProofStatus::Replaying => cx.t("replaying", "重放中"),
        ProofStatus::Rejected => cx.t("proof rejected", "验收未通过"),
        ProofStatus::Verified => cx.t("Lean verified", "Lean 验收通过"),
        ProofStatus::Interrupted => cx.t("proof interrupted", "验收中断"),
    }
}

fn card(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, lane: Lane) {
    let p = cx.p;
    let state = lane_state(cx, lane);
    let (accent, title, tagline, engine) = match lane {
        Lane::Baseline => (
            p.old,
            cx.t("Baseline", "基线"),
            cx.t("fixed algorithm", "既定算法"),
            cx.app.info.baseline.clone(),
        ),
        Lane::Adaptive => (
            p.rift,
            cx.t("Adaptive", "自适应"),
            proof_label(cx),
            cx.state
                .adaptive_model
                .clone()
                .unwrap_or_else(|| cx.app.info.agent.clone()),
        ),
    };
    let bold = Modifier::BOLD;
    let (label, color) = lane_label(cx, state, accent);
    let title = super::spaced(title);
    let note = format!("   {tagline} · {engine}");
    let note = if title.width() + note.width() <= area.width as usize {
        note
    } else if lane == Lane::Baseline {
        format!("   {engine}")
    } else {
        format!("   {tagline}")
    };
    let mut lines = vec![Line::from(vec![
        Span::styled(title, Style::new().fg(accent).add_modifier(bold)),
        Span::styled(note, cx.muted()),
    ])];
    let holds_primal = cx
        .state
        .effective
        .primal
        .is_some_and(|x| x.bound.source == lane);
    let holds_dual = cx.state.effective.dual.is_some_and(|x| x.source == lane);
    let star = |held: bool| {
        if held {
            Span::styled(" ★", Style::new().fg(accent))
        } else {
            Span::raw("")
        }
    };
    lines.push(Line::from(vec![
        Span::styled("● ", Style::new().fg(color)),
        Span::styled(pad(label, 10), Style::new().fg(color)),
        Span::styled(cx.t("P ", "原 "), cx.faint()),
        Span::styled(
            state
                .primal
                .map_or("—".into(), |x| format::value(x.bound.value.get())),
            cx.fg().add_modifier(bold),
        ),
        star(holds_primal),
        Span::styled(cx.t("   D ", "   对 "), cx.faint()),
        Span::styled(
            state
                .dual
                .map_or("—".into(), |x| format::value(x.value.get())),
            Style::new().fg(p.dual).add_modifier(bold),
        ),
        star(holds_dual),
    ]));
    match lane {
        Lane::Baseline => baseline_lines(cx, state, &mut lines),
        Lane::Adaptive => adaptive_lines(cx, &mut lines),
    }
    lines.truncate(area.height as usize);
    frame.render_widget(Paragraph::new(lines), area);
}

fn improvement(cx: &Ctx<'_>, primal: usize, dual: usize) -> Span<'static> {
    let last = [last_change(cx.points, primal), last_change(cx.points, dual)]
        .into_iter()
        .flatten()
        .max();
    Span::styled(
        match last {
            Some(ms) => format!(
                "{} {}",
                cx.t("improved", "最近改进"),
                cx.app
                    .lang
                    .ago(&format::span(cx.elapsed.saturating_sub(ms)))
            ),
            None => cx.t("no bound yet", "尚无界").into(),
        },
        cx.muted(),
    )
}

fn baseline_lines(cx: &Ctx<'_>, state: &LaneState, lines: &mut Vec<Line<'static>>) {
    let native = state
        .exit
        .as_ref()
        .and_then(|exit| exit.native_status.clone().or(exit.detail.clone()))
        .or(state.native_status.clone());
    let latest = cx
        .app
        .feeds
        .baseline
        .0
        .iter()
        .rev()
        .find(|line| !line.trim().is_empty())
        .cloned();
    lines.push(Line::from(vec![
        Span::styled(cx.t("log  ", "日志  "), cx.faint()),
        Span::styled(
            latest.map_or_else(|| "—".into(), |l| l.trim().to_owned()),
            cx.muted(),
        ),
    ]));
    let mut row = vec![improvement(cx, BASELINE_PRIMAL, BASELINE_DUAL)];
    let solutions = cx
        .app
        .feeds
        .entries()
        .filter(|e| e.who == Who::Baseline && e.mark == Mark::Accepted)
        .count();
    if solutions > 0 {
        row.push(Span::styled(
            format!("  ·  {solutions} {}", cx.t("accepted", "次接受")),
            cx.muted(),
        ));
    }
    lines.push(Line::from(row));
    if let Some(native) = native {
        lines.push(Line::from(vec![
            Span::styled(cx.t("native  ", "原生状态  "), cx.faint()),
            Span::styled(native, cx.muted()),
        ]));
    }
}

fn adaptive_lines(cx: &Ctx<'_>, lines: &mut Vec<Line<'static>>) {
    let p = cx.p;
    let transcript = &cx.app.feeds.transcript;
    let label = cx.t("latest  ", "动态  ");
    let mut now_line = vec![Span::styled(label, cx.faint())];
    if let Some(goal) = &cx.state.adaptive.goal
        && goal.blocked_since_ms.is_some()
    {
        let activity = if let Some(error) = &goal.last_error {
            first(error)
        } else if cx.state.termination.is_some() || cx.state.adaptive.status.has_exited() {
            cx.t("blocked at shutdown", "结束时仍处于阻塞状态").into()
        } else if cx.state.proof.status == ProofStatus::Preparing {
            cx.t("waiting for goal module", "等待证明目标编译").into()
        } else if cx.state.pending_verifications > 0 {
            cx.t("checking solutions", "等待候选解核验").into()
        } else if goal.status == AgentGoalStatus::Resuming {
            cx.t("starting a new turn", "正在启动新一轮").into()
        } else if cx.state.proof.status == ProofStatus::Replaying {
            cx.t("waiting for Replay", "等待证明验收").into()
        } else if cx
            .state
            .binding
            .as_ref()
            .is_some_and(|b| b.status == BindingStatus::Checking)
        {
            cx.t("waiting for model binding", "等待模型绑定").into()
        } else if goal.blocked_count == 1 {
            cx.t("waiting to retry", "等待重试").into()
        } else {
            cx.t("waiting for new progress", "等待新进展").into()
        };
        now_line.push(Span::styled(activity, cx.fg()));
    } else if transcript.message.trim().is_empty() {
        now_line.push(Span::styled(
            if transcript.thinking {
                cx.t("thinking…", "思考中…")
            } else {
                "—"
            },
            cx.muted().add_modifier(Modifier::ITALIC),
        ));
    } else {
        now_line.push(Span::styled(first(&transcript.message), cx.fg()));
    }
    lines.push(Line::from(now_line));
    lines.push(
        recovery_line(cx, false)
            .unwrap_or_else(|| Line::from(improvement(cx, ADAPTIVE_PRIMAL, ADAPTIVE_DUAL))),
    );
    let count = |mark| {
        cx.app
            .feeds
            .entries()
            .filter(|e| e.who == Who::Adaptive && e.mark == mark)
            .count()
    };
    let tokens = cx.state.statistics.adaptive_tokens;
    lines.push(Line::from(vec![
        Span::styled(cx.t("claims ", "声明 "), cx.faint()),
        Span::styled(format!("{}", count(Mark::Claim)), cx.fg()),
        Span::styled("  ✓ ", Style::new().fg(p.ok)),
        Span::styled(format!("{}", count(Mark::Accepted)), cx.fg()),
        Span::styled("  ✗ ", Style::new().fg(p.error)),
        Span::styled(format!("{}", count(Mark::Rejected)), cx.fg()),
        Span::styled("  ⟲ ", Style::new().fg(p.warning)),
        Span::styled(format!("{}", count(Mark::Revoked)), cx.fg()),
        Span::styled(format!(" · {} tok", format::tokens(tokens)), cx.muted()),
    ]));
}

pub fn binding(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let area = inset(area);
    let p = cx.p;
    if cx.state.no_verify {
        let lines = vec![
            Line::styled(
                cx.t("Formal verification off", "形式化验证已关闭"),
                Style::new().fg(p.warning).add_modifier(Modifier::BOLD),
            ),
            Line::styled(
                cx.t("MIPLIB solution checks on", "候选解仍由 MIPLIB 核验"),
                cx.fg(),
            ),
            Line::styled(
                cx.t(
                    "Adaptive bounds are agent reports",
                    "自适应全局界由 Agent 报告",
                ),
                cx.muted(),
            ),
        ];
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }
    let title = Span::styled(
        if crate::design::fixed_base() {
            cx.t("MPS translation", "MPS 直译")
        } else {
            cx.t("Model binding", "模型绑定")
        },
        Style::new().fg(p.binding).add_modifier(Modifier::BOLD),
    );
    let mut lines = Vec::new();
    if let Some(check) = &cx.state.binding {
        let (status, color) = match check.status {
            BindingStatus::Checking => (cx.t("checking", "核对中"), p.binding),
            BindingStatus::Translated => (cx.t("translated", "已直译"), p.ok),
            BindingStatus::Passed => (cx.t("matched", "一致"), p.ok),
            BindingStatus::Failed => (cx.t("failed", "未通过"), p.warning),
            BindingStatus::Interrupted => (cx.t("interrupted", "已中断"), p.muted),
        };
        lines.push(Line::from(vec![
            title,
            Span::styled(format!("  #{}  ", check.revision), cx.muted()),
            Span::styled(status, Style::new().fg(color)),
        ]));
        lines.push(Line::styled(
            format!("{} · {}", check.module, check.declaration),
            cx.fg(),
        ));
        lines.push(Line::styled(first(&check.detail), cx.muted()));
    } else {
        lines.push(Line::from(vec![
            title,
            Span::styled(
                if crate::design::fixed_base() {
                    cx.t("  Preparing", "  准备中")
                } else {
                    cx.t("  No submission", "  尚未提交")
                },
                cx.muted(),
            ),
        ]));
    }
    let proof = &cx.state.proof;
    if proof.status != ProofStatus::Idle {
        let label = proof_label(cx);
        let goal = proof
            .goal
            .as_ref()
            .map_or(String::new(), |g| format!(" G{}", g.goal_id));
        let premises = proof
            .replay
            .as_ref()
            .filter(|r| r.solver_premise_count > 0)
            .map(|r| {
                format!(
                    " · {} {}",
                    cx.t("solver premises", "求解器前提"),
                    r.solver_premise_count
                )
            })
            .unwrap_or_default();
        lines.insert(
            1,
            Line::styled(
                format!("{label}{goal} · #{}{premises}", proof.attempts),
                cx.fg(),
            ),
        );
        if let Some(error) = &proof.last_error {
            lines.insert(2, Line::styled(first(error), Style::new().fg(p.warning)));
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn first(text: &str) -> String {
    super::super::feed::first_line(text, 200)
}

/// One line per lane for narrow screens.
pub fn compact(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let p = cx.p;
    let lines: Vec<Line> = [(Lane::Baseline, p.old), (Lane::Adaptive, p.rift)]
        .into_iter()
        .map(|(lane, accent)| {
            let state = lane_state(cx, lane);
            let (label, color) = lane_label(cx, state, accent);
            let mut row = vec![
                Span::styled(
                    format!(" {}", pad(cx.app.lang.lane(lane), 9)),
                    Style::new().fg(accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled("● ", Style::new().fg(color)),
                Span::styled(
                    pad(label, if area.width < 50 { 6 } else { 10 }),
                    Style::new().fg(color),
                ),
            ];
            if lane == Lane::Adaptive
                && let Some(progress) = recovery_line(cx, true)
            {
                row.push(Span::raw(" "));
                row.extend(progress.spans);
            }
            row.push(Span::styled(
                format!(
                    " P {}  D {}",
                    state
                        .primal
                        .map_or("—".into(), |x| format::value(x.bound.value.get())),
                    state
                        .dual
                        .map_or("—".into(), |x| format::value(x.value.get()))
                ),
                cx.fg(),
            ));
            if lane == Lane::Adaptive {
                if cx.state.proof.status != ProofStatus::Idle {
                    row.push(Span::styled(format!("  {}", proof_label(cx)), cx.fg()));
                }
                if state
                    .goal
                    .as_ref()
                    .is_none_or(|g| g.blocked_since_ms.is_none())
                {
                    row.push(Span::styled(
                        format!("   {}", first(&cx.app.feeds.transcript.message)),
                        cx.muted(),
                    ));
                }
            }
            Line::from(row)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn pad(text: &str, width: usize) -> String {
    let used = text.width();
    format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}
