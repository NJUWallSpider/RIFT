//! Current bounds, sources and numeric gap.

use super::{
    super::app::{DUAL, GAP, PRIMAL, last_change},
    Ctx, format,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::Line,
    widgets::Paragraph,
};
use rift_core::{
    bounds::Gap,
    state::{AcceptedBound, TerminationReason},
};

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let [labels, values, sources] = Layout::vertical([Constraint::Length(1); 3]).areas(area);
    let inset = |r: Rect| Rect::new(r.x + 1, r.y, r.width.saturating_sub(2), 1);
    let (labels, values, sources) = (inset(labels), inset(values), inset(sources));
    let p = cx.p;
    let effective = &cx.state.effective;
    let primal = effective.primal.map(|x| x.bound);
    let dual = effective.dual;

    frame.render_widget(
        Paragraph::new(Line::styled(
            super::spaced(cx.t("Primal", "原始界")),
            cx.label(),
        )),
        labels,
    );
    frame.render_widget(
        Paragraph::new(Line::styled(super::spaced(cx.t("Gap", "差距")), cx.label()).centered()),
        labels,
    );
    frame.render_widget(
        Paragraph::new(
            Line::styled(super::spaced(cx.t("Dual", "对偶界")), cx.label()).right_aligned(),
        ),
        labels,
    );

    let number = |bound: Option<AcceptedBound>| {
        bound.map_or_else(|| "—".into(), |b| format::value(b.value.get()))
    };
    let bold = Modifier::BOLD;
    frame.render_widget(
        Paragraph::new(Line::styled(
            number(primal),
            Style::new().fg(p.primal).add_modifier(bold),
        )),
        values,
    );
    frame.render_widget(
        Paragraph::new(
            Line::styled(number(dual), Style::new().fg(p.dual).add_modifier(bold)).right_aligned(),
        ),
        values,
    );
    let (gap_text, gap_style) = gap_label(cx);
    frame.render_widget(
        Paragraph::new(Line::styled(gap_text, gap_style).centered()),
        values,
    );

    let source = |bound: Option<AcceptedBound>, series: usize| -> String {
        let Some(bound) = bound else {
            return cx.t("no accepted value yet", "尚无已接受的值").into();
        };
        let mut text = format!(
            "{} · {}",
            match bound.source {
                rift_core::state::Source::Witness => "Witness",
                rift_core::state::Source::Verift => "VERIFT",
                s => cx.app.lang.lane(s.lane().unwrap()),
            },
            cx.app.lang.trust(bound.trust)
        );
        if let Some(ms) = last_change(cx.points, series) {
            text.push_str(" · ");
            text.push_str(
                &cx.app
                    .lang
                    .ago(&format::span(cx.elapsed.saturating_sub(ms))),
            );
        }
        text
    };
    let lane_color = |bound: Option<AcceptedBound>| match bound.and_then(|b| b.source.lane()) {
        Some(rift_core::event::Lane::Adaptive) => p.rift,
        Some(rift_core::event::Lane::Baseline) => p.old,
        None => p.faint,
    };
    // Sources sit at the ends; the trend takes the middle only if it fits between them.
    let left = Line::styled(source(primal, PRIMAL), Style::new().fg(lane_color(primal)));
    let right = Line::styled(source(dual, DUAL), Style::new().fg(lane_color(dual)));
    let middle = Line::styled(trend(cx), cx.muted());
    let width = sources.width as usize;
    let sides = left.width().max(right.width()) * 2;
    if width >= sides + middle.width() + 4 {
        frame.render_widget(Paragraph::new(left), sources);
        frame.render_widget(Paragraph::new(right.right_aligned()), sources);
        frame.render_widget(Paragraph::new(middle.centered()), sources);
    } else if width >= left.width() + right.width() + 2 {
        frame.render_widget(Paragraph::new(left), sources);
        frame.render_widget(Paragraph::new(right.right_aligned()), sources);
    } else {
        frame.render_widget(Paragraph::new(middle.centered()), sources);
    }
}

fn gap_label(cx: &Ctx<'_>) -> (String, Style) {
    let p = cx.p;
    let bold = Modifier::BOLD;
    if let Some(termination) = &cx.state.termination
        && matches!(
            termination.reason,
            TerminationReason::Infeasible | TerminationReason::Unbounded
        )
    {
        return (
            cx.app.lang.reason(termination.reason).into(),
            Style::new().fg(p.ok).add_modifier(bold),
        );
    }
    match cx.state.effective.gap {
        Gap::Finite(gap)
            if cx.state.termination.as_ref().is_some_and(|t| {
                matches!(
                    t.reason,
                    TerminationReason::Optimal | TerminationReason::GapLimit
                )
            }) =>
        {
            (
                format!("{}  ✓", format::percent(gap.get())),
                Style::new().fg(p.ok).add_modifier(bold),
            )
        }
        Gap::Finite(gap)
            if gap.get() <= cx.app.info.gap_limit
                && cx
                    .state
                    .effective
                    .dual
                    .is_some_and(|d| d.trust == rift_core::claim::TrustLevel::AgentReported) =>
        {
            (
                format!(
                    "{}  {}",
                    format::percent(gap.get()),
                    cx.t("candidate", "候选")
                ),
                Style::new().fg(p.warning).add_modifier(bold),
            )
        }
        Gap::Finite(gap) => (
            format::percent(gap.get()),
            Style::new().fg(p.rift).add_modifier(bold),
        ),
        Gap::Infinite => ("∞".into(), Style::new().fg(p.rift).add_modifier(bold)),
        Gap::Unknown => ("—".into(), cx.muted().add_modifier(bold)),
    }
}

/// How the gap moved over the last minute.
fn trend(cx: &Ctx<'_>) -> String {
    let target = format!(
        "{} {}",
        cx.t("target", "目标"),
        format::percent(cx.app.info.gap_limit)
    );
    let Some(now) = cx.state.effective.gap.finite().map(|g| g.get()) else {
        return target;
    };
    let window = 60_000;
    let cutoff = cx.elapsed.saturating_sub(window);
    let before = cx
        .points
        .iter()
        .rev()
        .find(|point| point.ms <= cutoff)
        .and_then(|point| point.values[GAP]);
    match before {
        Some(before) if before > now && cx.elapsed >= window => format!(
            "▼ {} {}  ·  {target}",
            cx.t("from", "自"),
            format::percent(before)
        ),
        _ => target,
    }
}
