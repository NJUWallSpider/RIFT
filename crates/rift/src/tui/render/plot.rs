//! Right-continuous step plots. A value is held only until the next update.
//! Unknown intervals break a line. No interpolation across missing observations.
use super::{
    super::app::{DUAL, GAP, PRIMAL},
    Ctx, Point,
    rift::compact_value,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    if area.height < 5 || area.width < 38 {
        return;
    }
    let gap_width = if area.width >= 76 {
        area.width * 2 / 5
    } else {
        0
    };
    let bounds = Rect {
        width: area.width - gap_width,
        ..area
    };
    chart(
        frame,
        bounds,
        cx,
        &[(PRIMAL, cx.p.primal), (DUAL, cx.p.dual)],
    );
    if gap_width > 0 {
        chart(
            frame,
            Rect::new(bounds.right() + 2, area.y, gap_width - 2, area.height),
            cx,
            &[(GAP, cx.p.binding)],
        );
    }
}

fn title(frame: &mut Frame<'_>, a: Rect, cx: &Ctx<'_>, gap: bool, compressed: bool) {
    let p = cx.p;
    let mut spans = if gap {
        vec![Span::styled(
            cx.t("━ Gap", "━ 相对间隙"),
            Style::new().fg(p.binding).add_modifier(Modifier::BOLD),
        )]
    } else {
        vec![
            Span::styled(
                cx.t("━ Primal", "━ 原始界"),
                Style::new().fg(p.primal).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                cx.t("   ━ Dual", "   ━ 对偶界"),
                Style::new().fg(p.dual).add_modifier(Modifier::BOLD),
            ),
        ]
    };
    if compressed {
        spans.push(Span::styled(cx.t("   symlog", "   对称对数"), cx.muted()));
    }
    let row = Rect { height: 1, ..a };
    let title = Line::from(spans);
    let label = if cx.elapsed >= 10_000 {
        cx.t("log time", "对数时间")
    } else {
        cx.t("time", "时间")
    };
    let note = Line::styled(label, cx.muted());
    if title.width() + note.width() + 2 <= a.width as usize {
        frame.render_widget(Paragraph::new(note.right_aligned()), row);
    }
    frame.render_widget(Paragraph::new(title), row);
}

/// Compress long solve histories using log(1 + t / 100 ms), retaining the origin.
fn scale_t(t: f64, log: bool) -> f64 {
    if log { (t / 100.).ln_1p() } else { t }
}
fn scale_y(v: f64, log: bool) -> f64 {
    if !log {
        v
    } else if v.abs() <= 0.1 {
        v * 10.0
    } else {
        v.signum() * (2.0 + v.abs().log10())
    }
}

fn time_label(ms: f64) -> String {
    if ms < 1. {
        "0".into()
    } else if ms < 1000. {
        format!("{ms:.0}ms")
    } else if ms < 10_000. {
        format!("{:.1}s", ms / 1000.)
    } else if ms < 60_000. {
        format!("{:.0}s", ms / 1000.)
    } else {
        super::format::clock(ms as u64)
    }
}

fn chart(frame: &mut Frame<'_>, a: Rect, cx: &Ctx<'_>, series: &[(usize, Color)]) {
    let gap = series[0].0 == GAP;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut smallest = f64::INFINITY;
    for point in cx.points {
        for &(idx, _) in series {
            if let Some(v) = point.values[idx] {
                low = low.min(v);
                high = high.max(v);
                if v != 0. {
                    smallest = smallest.min(v.abs());
                }
            }
        }
    }
    let symlog = !gap && high.abs().max(low.abs()) > smallest.max(1.) * 100.;
    title(frame, a, cx, gap, symlog);
    if !low.is_finite() {
        let msg = if gap {
            cx.t("Waiting for a finite gap", "等待有限间隙")
        } else {
            cx.t("Waiting for bounds", "等待首个界")
        };
        frame.render_widget(
            Paragraph::new(Line::styled(msg, cx.muted()).centered()),
            Rect {
                y: a.y + a.height / 2,
                height: 1,
                ..a
            },
        );
        return;
    }
    if gap {
        low = 0.;
        high = high.max(cx.app.info.gap_limit);
    }
    let log = cx.elapsed >= 10_000;
    let time = scale_t(cx.elapsed.max(1) as f64, log);
    let number = |v: f64| {
        if gap {
            super::format::percent(v).replace(' ', "")
        } else {
            compact_value(v, 9)
        }
    };
    let (upper, lower) = (number(high), number(low));
    let margin = ((upper.len().max(lower.len()) + 1) as u16).clamp(4, 11);
    let graph = Rect::new(a.x + margin, a.y + 1, a.width - margin, a.height - 2);
    let xmax = graph.width - 1;
    let ymax = graph.height - 1;
    let first = scale_y(low, symlog);
    let last = scale_y(high, symlog);
    let x = |ms: u64| {
        (scale_t(ms as f64, log) / time * xmax as f64)
            .round()
            .clamp(0., xmax as f64) as u16
    };
    let y = |v: f64| {
        if first == last {
            return ymax / 2;
        }
        let v = scale_y(v, symlog);
        let f = if (last - first).is_finite() {
            (last - v) / (last - first)
        } else {
            (last / 2. - v / 2.) / (last / 2. - first / 2.)
        };
        (f * ymax as f64).round().clamp(0., ymax as f64) as u16
    };
    let buf = frame.buffer_mut();
    let grid = Style::new().fg(cx.p.hairline);
    for row in [0, ymax / 2, ymax] {
        buf.set_string(
            graph.x,
            graph.y + row,
            "╌".repeat(graph.width as usize),
            grid,
        );
    }
    for (row, text) in [(y(high), upper), (y(low), lower)] {
        buf.set_stringn(
            graph
                .x
                .saturating_sub((text.len() as u16).min(margin - 1) + 1),
            graph.y + row,
            text,
            (margin - 1) as usize,
            cx.muted(),
        );
    }
    let ticks = if xmax >= 42 { 4 } else { 2 };
    let mut right = graph.x;
    for i in 0..=ticks {
        let step = time * i as f64 / ticks as f64;
        let ms = if i == ticks {
            cx.elapsed as f64
        } else if log {
            step.exp_m1() * 100.
        } else {
            step
        };
        let label = time_label(ms);
        let w = label.len() as u16;
        let left = (graph.x + xmax * i / ticks)
            .saturating_sub(w / 2)
            .clamp(graph.x, graph.right() - w);
        if left < right
            || (i < ticks
                && left + w + 2 + time_label(cx.elapsed as f64).len() as u16 > graph.right())
        {
            continue;
        }
        buf.set_string(left, graph.bottom(), label, cx.muted());
        right = left + w + 1;
    }
    for &(idx, color) in series.iter().rev() {
        let color = Style::new().fg(color);
        let mut prev: Option<(u16, u16)> = None;
        for &Point { ms, ref values, .. } in cx.points {
            let next = values[idx].map(y);
            if prev.map(|(_, v)| v) == next {
                continue;
            }
            let col = x(ms);
            if let Some((start, old)) = prev {
                if col > start {
                    buf.set_string(
                        graph.x + start,
                        graph.y + old,
                        "─".repeat((col - start) as usize),
                        color,
                    );
                }
                if let Some(row) = next
                    && old != row
                {
                    let (top, bottom) = (old.min(row), old.max(row));
                    for r in top + 1..bottom {
                        buf.set_string(graph.x + col, graph.y + r, "│", color);
                    }
                    let (from, to) = if old < row {
                        ("┐", "└")
                    } else {
                        ("┘", "┌")
                    };
                    buf.set_string(
                        graph.x + col,
                        graph.y + old,
                        if start > col { "│" } else { from },
                        color,
                    );
                    buf.set_string(graph.x + col, graph.y + row, to, color);
                }
            }
            // Leave the turning cell intact when the next sample extends this step.
            let start = if prev.is_some() { col + 1 } else { col };
            prev = next.map(|r| (start, r));
        }
        if let Some((start, row)) = prev {
            if xmax > start {
                buf.set_string(
                    graph.x + start,
                    graph.y + row,
                    "─".repeat((xmax - start) as usize),
                    color,
                );
            }
            buf.set_string(graph.x + xmax, graph.y + row, "●", color);
        }
    }
}
