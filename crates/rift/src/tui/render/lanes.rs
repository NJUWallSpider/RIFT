//! Lane budgets, telemetry and activity. Only the Controller can label the solve complete.
use super::{
    super::app::{ADAPTIVE_DUAL, ADAPTIVE_PRIMAL, BASELINE_DUAL, BASELINE_PRIMAL, last_change},
    Ctx, format,
    rift::compact_value,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::{
    event::Lane,
    state::{AgentGoalStatus, LaneState, LaneStatus},
};
use unicode_width::UnicodeWidthStr;

fn status_color(cx: &Ctx<'_>, status: LaneStatus, accent: Color) -> Color {
    match status {
        LaneStatus::Running => accent,
        LaneStatus::Starting => cx.p.muted,
        LaneStatus::Completed => cx.p.ok,
        LaneStatus::Disabled | LaneStatus::Cancelled => cx.p.faint,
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

fn budget(cx: &Ctx<'_>, t: u32) -> String {
    format!(
        "{t} {}",
        cx.t(if t == 1 { "thread" } else { "threads" }, "线程")
    )
}

fn nodes(cx: &Ctx<'_>) -> String {
    let n = cx.app.nodes.as_deref().unwrap_or("—");
    format!("{n} {}", cx.t("nodes", "节点"))
}

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let p = cx.p;
    let w = area.width;
    let info = &cx.app.info;
    let lang = cx.app.lang;
    let compact = w < 80;
    let width = if w < 62 { 14 } else { 15 };
    let agent = cx.state.adaptive_model.as_deref().unwrap_or(&info.agent);
    let stats = &cx.state.statistics;
    let tokens = format!("{} tok", format::tokens(stats.adaptive_tokens));
    for (i, (lane, model, budget, state, accent, metric, first)) in [
        (
            Lane::Baseline,
            info.baseline.as_str(),
            budget(cx, info.baseline_threads),
            &cx.state.baseline,
            p.old,
            nodes(cx),
            BASELINE_PRIMAL,
        ),
        (
            Lane::Adaptive,
            agent,
            budget(cx, info.adaptive_threads),
            &cx.state.adaptive,
            p.rift,
            tokens,
            ADAPTIVE_PRIMAL,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (label, color) = lane_label(cx, state, accent);
        let mut spans = vec![
            Span::styled(
                pad(lang.lane(lane), 10),
                Style::new().fg(accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled("● ", Style::new().fg(color)),
            Span::styled(
                pad(label, if w < 62 { 9 } else { 12 }),
                Style::new().fg(color),
            ),
        ];
        if state.status == LaneStatus::Disabled {
            spans.push(Span::styled("--no-baseline", cx.faint()));
            frame.render_widget(
                Paragraph::new(Line::from(spans)),
                Rect {
                    y: area.y + i as u16,
                    height: 1,
                    ..area
                },
            );
            continue;
        }
        if !compact {
            let model = super::super::feed::first_line(model, 18);
            spans.push(Span::styled(pad(&model, 19), cx.fg()));
        }
        if lane == Lane::Adaptive
            && let Some(progress) = recovery_line(cx, compact)
        {
            spans.extend(progress.spans);
            frame.render_widget(
                Paragraph::new(Line::from(spans)),
                Rect {
                    y: area.y + i as u16,
                    height: 1,
                    ..area
                },
            );
            continue;
        }
        if w >= 62 {
            spans.push(Span::styled(pad(&budget, 12), cx.muted()));
        }
        spans.push(Span::styled(pad(&metric, width), cx.fg()));
        // Reserve space for complete values on both lanes. Omit optional
        // columns together when a terminal cannot fit them.
        let free = (w as usize).saturating_sub(spans.iter().map(Span::width).sum());
        if free >= 17 {
            let value = state
                .primal
                .map(|b| compact_value(b.bound.value.get(), 10))
                .unwrap_or_else(|| "—".into());
            let (tag, b) = if lane == Lane::Adaptive {
                (cx.t("claim", "报告"), state.dual)
            } else {
                (cx.t("dual", "对偶"), state.dual)
            };
            let bound = b
                .map(|d| compact_value(d.value.get(), 10))
                .unwrap_or_else(|| "—".into());
            if free >= 30 {
                spans.push(Span::styled("P ", cx.muted()));
                spans.push(Span::styled(pad(&value, 11), cx.fg()));
            }
            spans.push(Span::styled(format!("{tag} "), cx.muted()));
            spans.push(Span::styled(pad(&bound, 11), cx.fg()));
        }
        if free >= 45 {
            let other = match lane {
                Lane::Baseline => BASELINE_DUAL,
                Lane::Adaptive => ADAPTIVE_DUAL,
            };
            let change = [last_change(cx.points, first), last_change(cx.points, other)]
                .into_iter()
                .flatten()
                .max();
            if let Some(ms) = change {
                spans.push(Span::styled(
                    lang.ago(&format::span(cx.elapsed.saturating_sub(ms))),
                    cx.muted(),
                ));
            }
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect {
                y: area.y + i as u16,
                height: 1,
                ..area
            },
        );
    }
    if area.height > 2 {
        let mut line = vec![
            Span::styled(cx.t("Checked solutions  ", "已检查可行解  "), cx.muted()),
            Span::styled(stats.accepted_solutions.to_string(), cx.fg()),
            Span::styled(cx.t("    Pending  ", "    待检查  "), cx.muted()),
            Span::styled(cx.state.pending_verifications.to_string(), cx.fg()),
        ];
        if w >= 64 {
            line.push(Span::styled(
                cx.t("    Conflicts  ", "    冲突  "),
                cx.muted(),
            ));
            line.push(Span::styled(stats.conflicts.to_string(), cx.fg()));
        }
        if let Some(mib) = info.memory_mib {
            line.push(Span::styled(
                format!("    {} {mib} MiB", cx.t("Memory cap", "内存上限")),
                cx.muted(),
            ));
        } else if info.observer && w >= 90 {
            line.push(Span::styled(
                format!(
                    "    {} {} tok",
                    cx.t("Observer", "观察员"),
                    format::tokens(stats.observer_tokens)
                ),
                cx.muted(),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(line)),
            Rect {
                y: area.y + 2,
                height: 1,
                ..area
            },
        );
    }
}

fn pad(text: &str, width: usize) -> String {
    if text.width() > width.saturating_sub(1) {
        let mut out = String::new();
        for c in text.chars() {
            if out.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) + 2 > width {
                break;
            }
            out.push(c);
        }
        out.push('…');
        while out.width() < width {
            out.push(' ');
        }
        return out;
    }
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}
