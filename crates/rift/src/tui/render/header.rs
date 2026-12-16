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
    event::Lane,
    state::{SessionPhase, TerminationReason},
};

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let p = cx.p;
    let info = &cx.app.info;
    let row = Rect::new(area.x, area.y, area.width, 1);
    let sense = match cx.state.objective_sense {
        ObjectiveSense::Minimize => cx.t("min", "最小化"),
        ObjectiveSense::Maximize => cx.t("max", "最大化"),
    };
    let mut left = vec![
        Span::styled(" ◤", Style::new().fg(p.foreground)),
        Span::styled("╱", Style::new().fg(p.rift).add_modifier(Modifier::BOLD)),
        Span::styled("▌ ", Style::new().fg(p.foreground)),
        Span::styled(
            "R I F T",
            Style::new().fg(p.foreground).add_modifier(Modifier::BOLD),
        ),
        Span::styled("   ", cx.faint()),
        Span::styled(info.model.clone(), cx.fg().add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {sense}"), cx.muted()),
    ];
    let model_width = left.len();
    if area.width >= 110 {
        left.push(Span::styled("    ", cx.faint()));
        left.push(Span::styled(info.baseline.clone(), Style::new().fg(p.old)));
        left.push(Span::styled(" ╱ ", Style::new().fg(p.rift)));
        let agent = cx
            .state
            .adaptive_model
            .clone()
            .or_else(|| info.agent.clone())
            .unwrap_or_else(|| "Codex".into());
        left.push(Span::styled(agent, Style::new().fg(p.rift)));
    }
    let (status, color) = status(cx);
    let spent = cx.spent();
    let limit = info.time_limit_ms.max(1);
    let bar_width = if area.width >= 100 { 14 } else { 8 };
    let filled = (spent as f64 / limit as f64 * bar_width as f64 * 8.0).round() as usize;
    let mut right = vec![
        Span::styled("● ", Style::new().fg(color)),
        Span::styled(status, Style::new().fg(color).add_modifier(Modifier::BOLD)),
        Span::styled(
            format!(
                "   {} / {} ",
                format::clock(spent),
                format::clock(info.time_limit_ms)
            ),
            cx.fg(),
        ),
    ];
    if area.width >= 90 {
        right.extend(bar(filled, bar_width, p.muted, p.hairline));
    } else if area.width < 64 {
        right.truncate(2);
    }
    right.push(Span::raw(" "));
    let right = Line::from(right);
    let available = area.width.saturating_sub(right.width() as u16 + 1);
    // Preserve the run state even with a long model name or a narrow window.
    if left.iter().map(Span::width).sum::<usize>() > available as usize {
        left.truncate(model_width);
        if left.iter().map(Span::width).sum::<usize>() > available as usize {
            left.pop();
        }
    }
    frame.render_widget(
        Paragraph::new(Line::from(left)),
        Rect {
            width: available,
            ..row
        },
    );
    frame.render_widget(Paragraph::new(right.right_aligned()), row);

    let second = Rect::new(area.x, area.y + 1, area.width, 1);
    let mut detail = vec![Span::styled("    ", cx.faint())];
    if let Some(termination) = &cx.state.termination {
        let lane = if termination.basis == rift_core::proof::Basis::Verift {
            None
        } else {
            proved_by(cx)
        };
        let mut text = String::new();
        if let Some(lane) = lane {
            text.push_str(&format!(
                "{} {}",
                cx.t("concluded by", "结论来自"),
                cx.app.lang.lane(lane)
            ));
        }
        if let Some(trust) = termination.trust {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(cx.app.lang.trust(trust));
        }
        if let Some(detail_text) = &termination.detail {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(&super::super::feed::first_line(detail_text, 100));
        }
        if text.is_empty() {
            text = format!(
                "{} {}",
                cx.t("finished after", "运行时长"),
                format::span(termination.elapsed_ms)
            );
        }
        detail.push(Span::styled(text, Style::new().fg(color)));
    } else {
        let mut parts = vec![format!(
            "{} {}",
            cx.t("gap target", "差距目标"),
            format::percent(info.gap_limit)
        )];
        parts.push(format!(
            "{} {}",
            info.threads,
            cx.t("cores per lane", "核/路线")
        ));
        if cx.state.pending_verifications > 0 {
            parts.push(format!(
                "{} {}",
                cx.state.pending_verifications,
                cx.t("verifying", "个待核验")
            ));
        }
        detail.push(Span::styled(parts.join("  ·  "), cx.muted()));
    }
    frame.render_widget(Paragraph::new(Line::from(detail)), second);
}

fn bar(eighths: usize, width: usize, fill: Color, empty: Color) -> Vec<Span<'static>> {
    const PARTS: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let full = (eighths / 8).min(width);
    let part = if full < width { PARTS[eighths % 8] } else { "" };
    let rest = width - full - usize::from(!part.is_empty());
    vec![
        Span::styled("█".repeat(full), Style::new().fg(fill)),
        Span::styled(part, Style::new().fg(fill).bg(empty)),
        Span::styled("█".repeat(rest), Style::new().fg(empty)),
    ]
}

pub fn status(cx: &Ctx<'_>) -> (String, Color) {
    let p = cx.p;
    if let Some(termination) = &cx.state.termination {
        let color = match termination.reason {
            TerminationReason::Optimal
            | TerminationReason::GapLimit
            | TerminationReason::Infeasible
            | TerminationReason::Unbounded => p.ok,
            TerminationReason::Inconsistent | TerminationReason::Error => p.error,
            _ => p.warning,
        };
        return (cx.app.lang.reason(termination.reason).into(), color);
    }
    let color = match cx.state.phase {
        SessionPhase::Running => p.rift,
        _ => p.muted,
    };
    (cx.app.lang.phase(cx.state.phase).into(), color)
}

/// Which lane's claims support the conclusion, when they all come from one lane.
pub fn proved_by(cx: &Ctx<'_>) -> Option<Lane> {
    let termination = cx.state.termination.as_ref()?;
    let supporting = &termination.supporting_claims;
    let lanes: Vec<Lane> = [
        cx.state.effective.primal.map(|p| p.bound),
        cx.state.effective.dual,
    ]
    .into_iter()
    .flatten()
    .filter(|bound| supporting.contains(&bound.claim_id))
    .filter_map(|bound| bound.source.lane())
    .collect();
    let first = *lanes.first()?;
    lanes.iter().all(|&lane| lane == first).then_some(first)
}
