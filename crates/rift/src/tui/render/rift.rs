//! The gap gauge: primal and dual close in from both sides; what remains open is the rift.

use super::{
    super::app::{DUAL, GAP, PRIMAL, last_change},
    Ctx, format,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::{
    bounds::Gap,
    state::{AcceptedBound, TerminationReason},
};

/// How open the rift is: 1 at a 100 % gap, 0 at the target, on a log scale.
pub fn openness(gap: f64, target: f64) -> f64 {
    if gap <= target.max(0.0) {
        return 0.0;
    }
    let floor = target.max(1e-9).log10();
    let value = gap.max(1e-12).log10();
    ((value - floor) / (0.0 - floor)).clamp(0.02, 1.0)
}

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let rows = Layout::vertical(if area.height >= 5 {
        vec![Constraint::Length(1); 5]
    } else {
        vec![Constraint::Length(1); 4]
    })
    .split(area);
    let (labels, values, gauge, sources) = if rows.len() == 5 {
        (rows[1], rows[2], rows[3], rows[4])
    } else {
        (rows[0], rows[1], rows[2], rows[3])
    };
    let inset = |r: Rect| Rect::new(r.x + 1, r.y, r.width.saturating_sub(2), 1);
    let (labels, values, gauge, sources) =
        (inset(labels), inset(values), inset(gauge), inset(sources));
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

    frame.render_widget(Paragraph::new(track(cx, gauge.width as usize)), gauge);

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
        Gap::Finite(gap) if gap.get() <= cx.app.info.gap_limit => (
            format!("{}  ✓", format::percent(gap.get())),
            Style::new().fg(p.ok).add_modifier(bold),
        ),
        Gap::Finite(gap) => (
            format::percent(gap.get()),
            Style::new().fg(p.rift).add_modifier(bold),
        ),
        Gap::Infinite => ("∞".into(), Style::new().fg(p.rift).add_modifier(bold)),
        Gap::Unknown => ("—".into(), cx.muted().add_modifier(bold)),
    }
}

/// The closing band. Its middle shows the remaining gap as a jagged rift.
fn track(cx: &Ctx<'_>, width: usize) -> Line<'static> {
    let p = cx.p;
    if width < 8 {
        return Line::default();
    }
    let target = cx.app.info.gap_limit;
    let open = match cx.state.effective.gap {
        Gap::Finite(gap) => Some(openness(gap.get(), target)),
        Gap::Infinite => Some(1.0),
        Gap::Unknown => None,
    };
    let left_color = if cx.state.effective.primal.is_some() {
        p.primal
    } else {
        p.hairline
    };
    let right_color = if cx.state.effective.dual.is_some() {
        p.dual
    } else {
        p.hairline
    };
    let Some(open) = open else {
        // Nothing to compare yet: the whole band is still the rift.
        let pattern: String = (0..width)
            .map(|i| if i % 2 == 0 { '╱' } else { '╲' })
            .collect();
        return Line::styled(pattern, Style::new().fg(p.hairline));
    };
    let rift = ((open * width as f64).round() as usize).clamp(0, width);
    if rift == 0 {
        let half = width / 2;
        return Line::from(vec![
            Span::styled("━".repeat(half), Style::new().fg(left_color)),
            Span::styled("╋", Style::new().fg(p.ok).add_modifier(Modifier::BOLD)),
            Span::styled("━".repeat(width - half - 1), Style::new().fg(right_color)),
        ]);
    }
    let rift = rift.max(3);
    let left = (width - rift) / 2;
    let right = width - rift - left;
    // A jagged seam, like the slash through the mark.
    let seam: String = (0..rift - 2)
        .map(|i| match i % 3 {
            0 => '╱',
            1 => '╲',
            _ => ' ',
        })
        .collect();
    Line::from(vec![
        Span::styled("━".repeat(left), Style::new().fg(left_color)),
        Span::styled("▶", Style::new().fg(left_color)),
        Span::styled(seam, Style::new().fg(p.rift)),
        Span::styled("◀", Style::new().fg(right_color)),
        Span::styled("━".repeat(right), Style::new().fg(right_color)),
    ])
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

#[cfg(test)]
mod tests {
    use super::openness;

    #[test]
    fn openness_is_log_scaled_between_full_gap_and_target() {
        assert_eq!(openness(1.0, 1e-4), 1.0);
        assert!((openness(1e-2, 1e-4) - 0.5).abs() < 1e-9);
        assert_eq!(openness(1e-4, 1e-4), 0.0);
        assert_eq!(openness(5.0, 1e-4), 1.0);
        assert!(openness(1.1e-4, 1e-4) > 0.0);
    }
}
