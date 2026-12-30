//! Values and provenance stay together. Only a Controller decision signals success.
use super::{Ctx, format};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Line,
    widgets::{Block, Paragraph},
};
use rift_core::{
    bounds::{Gap, ObjectiveSense},
    claim::TrustLevel,
    display::DisplayBound,
};
use unicode_width::UnicodeWidthStr;

pub(crate) fn gap_text(gap: Gap) -> String {
    match gap {
        Gap::Finite(n) => format::percent(n.get()),
        Gap::Infinite => "∞".into(),
        Gap::Unknown => "—".into(),
    }
}

fn source(cx: &Ctx<'_>, bound: Option<DisplayBound>, width: usize) -> String {
    let Some(b) = bound else {
        return cx.t("Waiting", "等待中").to_string();
    };
    let lane = cx.app.lang.lane(b.source);
    let trust = match b.trust {
        TrustLevel::MiplibVerified => cx.t("checked", "已检查"),
        TrustLevel::SolverReported => cx.t("solver", "求解器"),
        TrustLevel::LeanReplayed => "Lean",
        TrustLevel::AgentReported => return cx.t("Reported", "未证报告").into(),
    };
    let label = format!("{lane} · {trust}");
    if label.width() <= width {
        label
    } else {
        trust.into()
    }
}

pub(super) fn compact_value(v: f64, width: usize) -> String {
    let value = format::value(v);
    if value.len() <= width {
        return value;
    }
    let plain = value.replace(',', "");
    if plain.len() <= width {
        return plain;
    }
    for n in (0..=6).rev() {
        let scientific = format!("{v:.n$e}");
        if scientific.len() <= width {
            return scientific;
        }
    }
    "…".into()
}

pub fn bound_name(cx: &Ctx<'_>) -> &'static str {
    if cx.state.objective_sense == ObjectiveSense::Minimize {
        cx.t("Lower bound", "下界")
    } else {
        cx.t("Upper bound", "上界")
    }
}

pub fn draw(frame: &mut Frame<'_>, a: Rect, cx: &Ctx<'_>) {
    let p = cx.p;
    let primal = cx.bounds.primal;
    let dual = cx.bounds.dual;
    let count = if a.width >= 72 { 4 } else { 3 };
    let gap = gap_text(cx.bounds.gap);
    let target = format::percent(cx.app.info.gap_limit);
    for i in 0..count {
        let start = i * a.width / count;
        let end = (i + 1) * a.width / count;
        let mut col = Rect::new(a.x + start, a.y, end - start - 1, a.height);
        frame.render_widget(Block::new().style(Style::new().bg(p.surface)), col);
        col.x += 1;
        col.width -= 1;
        let w = col.width as usize;
        let number = |b: Option<DisplayBound>| {
            b.map_or_else(|| "—".into(), |b| compact_value(b.value.get(), w))
        };
        let (label, value, detail, color): (&str, String, String, Color) = match i {
            0 => (
                cx.t(if w >= 13 { "BEST FEASIBLE" } else { "BEST" }, "最佳可行解"),
                number(primal),
                source(cx, primal, w),
                p.primal,
            ),
            1 => (
                if dual.is_some_and(|d| d.trust == TrustLevel::AgentReported) {
                    cx.t("REPORTED", "未证报告")
                } else if cx.state.objective_sense == ObjectiveSense::Minimize {
                    cx.t("LOWER BOUND", "可用下界")
                } else {
                    cx.t("UPPER BOUND", "可用上界")
                },
                number(dual),
                source(cx, dual, w),
                p.dual,
            ),
            2 => {
                let goal = if w >= 17 {
                    format!("{} {target}", cx.t("Target", "目标"))
                } else {
                    format!("≤ {target}")
                };
                let value = gap.clone();
                let reported = dual.is_some_and(|d| d.trust == TrustLevel::AgentReported);
                (
                    if reported {
                        cx.t(
                            if w >= 12 { "REPORTED GAP" } else { "REPORTED" },
                            "报告间隙",
                        )
                    } else if w >= 16 {
                        cx.t("RELATIVE GAP", "相对间隙")
                    } else {
                        cx.t("GAP", "间隙")
                    },
                    value,
                    goal,
                    if reported { p.warning } else { p.foreground },
                )
            }
            _ => {
                let remaining = cx.app.info.time_limit_ms.saturating_sub(cx.spent());
                let spent = cx.spent() as f64 / cx.app.info.time_limit_ms.max(1) as f64;
                let note = format!("{:.1}% {}", spent * 100.0, cx.t("used", "已用"));
                (
                    cx.t("TIME LEFT", "剩余时间"),
                    format::clock(remaining),
                    note,
                    p.foreground,
                )
            }
        };
        for (dy, (text, style)) in [
            (label.to_string(), cx.label()),
            (value, Style::new().fg(color).add_modifier(Modifier::BOLD)),
            (detail, cx.muted()),
        ]
        .into_iter()
        .enumerate()
        {
            frame.render_widget(
                Paragraph::new(Line::styled(text, style)),
                Rect {
                    height: 1,
                    y: a.y + dy as u16,
                    ..col
                },
            );
        }
    }
}
