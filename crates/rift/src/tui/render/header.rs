//! Session identity, mode and time budget, including on narrow terminals.
use super::{Ctx, format};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::{
    bounds::ObjectiveSense,
    claim::TrustLevel,
    state::{SessionPhase, TerminationReason},
};

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let p = cx.p;
    let (label, ink) = status(cx);
    let row = Rect::new(area.x, area.y, area.width, 1);
    let time = format::clock(cx.spent());
    let budget = format::clock(cx.app.info.time_limit_ms);
    let timer = if area.width >= 64 {
        format!("  {time} / {budget} ")
    } else {
        format!(" {time} ")
    };
    let mut right = Line::from(vec![
        Span::styled(
            format!("● {label}"),
            Style::new().fg(ink).add_modifier(Modifier::BOLD),
        ),
        Span::styled(&timer, cx.fg()),
    ]);
    if right.width() + 28 > area.width as usize {
        right = Line::styled(
            format!(" {label} "),
            Style::new().fg(ink).add_modifier(Modifier::BOLD),
        );
    }
    let left = Rect {
        width: area.width.saturating_sub(right.width() as u16 + 1),
        ..row
    };
    let sense = match cx.state.objective_sense {
        ObjectiveSense::Minimize => cx.t("min", "最小化"),
        ObjectiveSense::Maximize => cx.t("max", "最大化"),
    };
    let mut spans = if area.width < 58 {
        vec![Span::styled(" RIFT ", cx.label())]
    } else {
        vec![
            Span::styled(" ◢", cx.fg()),
            Span::styled("╱", Style::new().fg(p.rift).add_modifier(Modifier::BOLD)),
            Span::styled("◤ RIFT ", cx.fg().add_modifier(Modifier::BOLD)),
        ]
    };
    if cx.app.replay.is_some() {
        spans.push(Span::styled(
            cx.t(" REPLAY ", " 回放 "),
            Style::new()
                .fg(p.background)
                .bg(p.rift)
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans.push(Span::styled(
        format!(
            "  {}",
            super::super::feed::first_line(&cx.app.info.model, 128)
        ),
        cx.fg().add_modifier(Modifier::BOLD),
    ));
    if spans.iter().map(Span::width).sum::<usize>()
        + 2
        + unicode_width::UnicodeWidthStr::width(sense)
        <= left.width as usize
    {
        spans.push(Span::styled(format!("  {sense}"), cx.muted()));
    }
    if let Some(playback) = cx.app.replay
        && area.width >= 88
    {
        spans.push(Span::styled(
            format!("   {}", playback.label(cx.app.lang)),
            Style::new().fg(p.rift),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), left);
    frame.render_widget(Paragraph::new(right.right_aligned()), row);

    let spent = cx.spent();
    let limit = cx.app.info.time_limit_ms.max(1);
    let used = ((area.width as u64 * spent) / limit) as usize;
    let track = Line::from(vec![
        Span::styled("━".repeat(used), Style::new().fg(p.rift)),
        Span::styled(
            "─".repeat(area.width as usize - used),
            Style::new().fg(p.hairline),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(track),
        Rect {
            y: area.y + 1,
            ..row
        },
    );
}

pub fn status(cx: &Ctx<'_>) -> (&'static str, Color) {
    let p = cx.p;
    if let Some(t) = &cx.state.termination {
        let success = matches!(
            t.reason,
            TerminationReason::Optimal
                | TerminationReason::Infeasible
                | TerminationReason::Unbounded
        );
        if success && t.trust == Some(TrustLevel::AgentReported) {
            return (cx.t("REPORTED", "未证报告"), p.warning);
        }
        if t.reason == TerminationReason::Optimal {
            return (cx.t("SOLVED", "已达标"), p.ok);
        }
        let color = match t.reason {
            TerminationReason::Infeasible | TerminationReason::Unbounded => p.ok,
            TerminationReason::Error | TerminationReason::Inconsistent => p.error,
            _ => p.warning,
        };
        return (cx.app.lang.reason(t.reason), color);
    }
    let color = if cx.state.phase == SessionPhase::Running {
        p.rift
    } else {
        p.muted
    };
    (cx.app.lang.phase(cx.state.phase), color)
}
