//! Scrollable streams: the event timeline, agent activity, solver log and reports.

use super::{
    super::feed::{Entry, Mark, Severity, Who},
    Ctx, format,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr;

/// While following, pin to the newest row. While reading, keep the first visible row.
fn scrolled(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, lines: Vec<Line<'_>>, wrap: bool) {
    if area.height == 0 {
        return;
    }
    let lines = if wrap {
        wrap_lines(lines, area.width as usize)
    } else {
        lines
    };
    let height = area.height as usize;
    let last = lines.len().saturating_sub(height);
    cx.app.scroll_end.set(last);
    cx.app.page_size.set(height.saturating_sub(1).max(1));
    let start = if cx.app.follow {
        last
    } else {
        cx.app.scroll.min(last)
    };
    let end = (start + height).min(lines.len());
    let visible: Vec<Line> = lines.into_iter().skip(start).take(end - start).collect();
    frame.render_widget(Paragraph::new(visible), area);
    if !cx.app.follow && cx.app.view != super::View::Proof && area.width > 12 {
        let tag = Line::styled(
            cx.t(" ⏸ scrolled ", " ⏸ 已暂停跟随 "),
            Style::new().fg(cx.p.warning),
        )
        .right_aligned();
        frame.render_widget(
            Paragraph::new(tag),
            Rect::new(area.x, area.y.saturating_sub(1), area.width, 1),
        );
    }
}

/// Hard-wraps styled lines to a width so scrolling counts screen rows.
fn wrap_lines(lines: Vec<Line<'_>>, width: usize) -> Vec<Line<'static>> {
    let width = width.max(8);
    let mut out = Vec::new();
    for line in lines {
        let mut row: Vec<Span<'static>> = Vec::new();
        let mut used = 0;
        let indent = line
            .spans
            .first()
            .map(|s| s.content.width())
            .filter(|&w| w <= 16)
            .unwrap_or(0);
        for span in line.spans {
            let mut chunk = String::new();
            for ch in span.content.chars() {
                let w = UnicodeWidthStr::width(ch.encode_utf8(&mut [0; 4]) as &str);
                if used + w > width {
                    if !chunk.is_empty() {
                        row.push(Span::styled(std::mem::take(&mut chunk), span.style));
                    }
                    out.push(Line::from(std::mem::take(&mut row)));
                    row.push(Span::raw(" ".repeat(indent)));
                    used = indent;
                }
                chunk.push(ch);
                used += w;
            }
            if !chunk.is_empty() {
                row.push(Span::styled(chunk, span.style));
            }
        }
        out.push(Line::from(row));
    }
    out
}

fn who_style(cx: &Ctx<'_>, who: Who) -> (&'static str, Color) {
    match who {
        Who::Baseline => (cx.t("baseline", "基线"), cx.p.old),
        Who::Adaptive => (cx.t("adaptive", "自适应"), cx.p.rift),
        Who::Binding => (cx.t("binding", "绑定"), cx.p.binding),
        Who::Observer => (cx.t("observer", "观察员"), cx.p.muted),
        Who::Controller => (cx.t("control", "控制器"), cx.p.faint),
    }
}

fn glyph(cx: &Ctx<'_>, entry: &Entry) -> (&'static str, Color) {
    let p = cx.p;
    match entry.mark {
        Mark::Accepted => ("✓", p.ok),
        Mark::Rejected => ("✗", p.error),
        Mark::Revoked => ("⟲", p.warning),
        Mark::Feedback => ("↩", p.warning),
        Mark::Claim => ("◇", p.foreground),
        Mark::Start => ("▸", p.muted),
        Mark::Exit => ("■", p.muted),
        Mark::Status => ("·", p.muted),
        Mark::Report => ("❝", p.muted),
        Mark::Stop => ("◼", p.warning),
        Mark::Done => ("◆", p.rift),
    }
}

/// Pads by display width so CJK labels align with Latin ones.
fn pad_to(text: &str, width: usize) -> String {
    let used = UnicodeWidthStr::width(text);
    format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}

fn entry_line(cx: &Ctx<'_>, entry: &Entry, full: bool) -> Line<'static> {
    let (name, who_color) = who_style(cx, entry.who);
    let (mark, mark_color) = glyph(cx, entry);
    let text_style = match entry.severity {
        Severity::Quiet => cx.muted(),
        Severity::Info => cx.fg(),
        Severity::Good => Style::new()
            .fg(cx.p.foreground)
            .add_modifier(Modifier::BOLD),
        Severity::Warn => Style::new().fg(cx.p.warning),
        Severity::Bad => Style::new().fg(cx.p.error),
    };
    let mut spans = vec![
        Span::styled(format!("{:>8} ", format::clock(entry.ms)), cx.faint()),
        Span::styled(format!("{mark} "), Style::new().fg(mark_color)),
    ];
    let width = if full { 10 } else { 9 };
    spans.push(Span::styled(
        pad_to(name, width),
        Style::new().fg(who_color),
    ));
    spans.push(Span::styled(entry.text.clone(), text_style));
    if entry.repeats > 1 {
        spans.push(Span::styled(format!("  ×{}", entry.repeats), cx.faint()));
    }
    if full {
        spans.push(Span::styled(format!("  #{}", entry.id), cx.faint()));
    }
    Line::from(spans)
}

/// Folds adjacent entries with the same key after filtering the timeline.
fn fold(entries: &[&Entry]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(last) = out.last_mut()
            && entry.key.is_some()
            && last.key == entry.key
        {
            let repeats = last.repeats + entry.repeats;
            *last = (*entry).clone();
            last.repeats = repeats;
        } else {
            out.push((*entry).clone());
        }
    }
    out
}

/// The overview keeps what changes the picture: solutions, conflicts, stops and agent claims.
fn headline(entry: &Entry) -> bool {
    match entry.mark {
        Mark::Accepted => entry.who == Who::Adaptive || entry.value.is_some(),
        Mark::Claim => entry.who == Who::Adaptive,
        Mark::Rejected | Mark::Revoked | Mark::Feedback | Mark::Stop | Mark::Done => true,
        Mark::Start => entry.who != Who::Controller && entry.severity != Severity::Quiet,
        Mark::Status => matches!(entry.who, Who::Adaptive | Who::Binding | Who::Controller),
        Mark::Exit => entry.severity == Severity::Warn || entry.severity == Severity::Bad,
        Mark::Report => false,
    }
}

pub fn timeline(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, full: bool) {
    if area.height < 2 {
        return;
    }
    let entries: Vec<&Entry> = cx
        .app
        .feeds
        .entries()
        .filter(|e| full || headline(e))
        .collect();
    let folded = fold(&entries);
    let note = Line::styled(
        format!("{} {}", folded.len(), cx.t("events", "条事件")),
        cx.faint(),
    );
    super::section(frame, area, cx, cx.t("Timeline", "时间线"), note);
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(
                cx.t("  Waiting for events…", "  等待事件…"),
                cx.faint(),
            )),
            body,
        );
        return;
    }
    let lines = folded
        .into_iter()
        .map(|e| entry_line(cx, &e, full))
        .collect();
    if full {
        scrolled(frame, body, cx, lines, true);
    } else {
        // The overview always follows; it truncates instead of wrapping.
        let height = body.height as usize;
        let lines: Vec<Line> = lines;
        let start = lines.len().saturating_sub(height);
        frame.render_widget(Paragraph::new(lines[start..].to_vec()), body);
    }
}

pub fn baseline(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let log = &cx.app.feeds.baseline.0;
    let note = Line::styled(cx.app.info.baseline.clone(), Style::new().fg(cx.p.old));
    super::section(
        frame,
        area,
        cx,
        cx.t("Baseline · solver log", "基线 · 求解器日志"),
        note,
    );
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    let lines: Vec<Line> = log
        .iter()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            let style = if ["error", "infeasible", "failed"]
                .iter()
                .any(|k| lower.contains(k))
            {
                Style::new().fg(cx.p.error)
            } else if ["gap", "bound", "objective", "solution", "optimal"]
                .iter()
                .any(|k| lower.contains(k))
            {
                cx.fg()
            } else {
                cx.muted()
            };
            Line::styled(line.clone(), style)
        })
        .collect();
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(
                if cx.state.baseline.status == rift_core::state::LaneStatus::Disabled {
                    cx.t(
                        "  Baseline disabled (--no-baseline).",
                        "  基线已关闭（--no-baseline）。",
                    )
                } else {
                    cx.t("  No solver output yet.", "  尚无求解器输出。")
                },
                cx.faint(),
            )),
            body,
        );
        return;
    }
    scrolled(frame, body, cx, lines, true);
}

fn reports(cx: &Ctx<'_>) -> Vec<(u64, String)> {
    let live = &cx.app.feeds.reports.0;
    if !live.is_empty() {
        return live.iter().map(|r| (r.ms, r.text.clone())).collect();
    }
    // The event journal can have a report before the detailed feed is available.
    cx.app
        .feeds
        .entries()
        .filter(|e| e.mark == Mark::Report)
        .map(|e| (e.ms, e.text.clone()))
        .collect()
}

pub(super) fn details(
    frame: &mut Frame<'_>,
    area: Rect,
    cx: &Ctx<'_>,
    title: &str,
    lines: Vec<Line<'_>>,
) {
    super::section(frame, area, cx, title, Line::default());
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    scrolled(frame, body, cx, lines, true);
}

pub fn observer(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    super::section(
        frame,
        area,
        cx,
        cx.t("Observer · reports", "观察员 · 汇报"),
        Line::default(),
    );
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    let reports = reports(cx);
    if reports.is_empty() {
        let text = if cx.app.info.observer {
            cx.t(
                "  The observer reports once the run has been going for a few seconds.",
                "  求解持续几秒后，观察员会开始汇报。",
            )
        } else {
            cx.t(
                "  The observer is off for this run.",
                "  本次运行未启用观察员。",
            )
        };
        frame.render_widget(Paragraph::new(Line::styled(text, cx.faint())), body);
        return;
    }
    let mut lines = Vec::new();
    for (ms, text) in reports {
        lines.push(Line::from(vec![
            Span::styled(format!("{:>8} ", format::clock(ms)), cx.faint()),
            Span::styled("❝", Style::new().fg(cx.p.rift)),
        ]));
        for paragraph in text.lines().filter(|l| !l.trim().is_empty()) {
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(9)),
                Span::styled(paragraph.trim().to_owned(), cx.fg()),
            ]));
        }
        lines.push(Line::default());
    }
    scrolled(frame, body, cx, lines, true);
}

/// The overview's observer panel: the newest report in full, then older ones while they fit.
pub fn observer_panel(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    if area.height < 3 {
        return;
    }
    let reports = reports(cx);
    let note = reports.last().map_or_else(Line::default, |(ms, _)| {
        Line::styled(
            format!(
                "{} · {}",
                reports.len(),
                cx.app
                    .lang
                    .ago(&format::span(cx.elapsed.saturating_sub(*ms)))
            ),
            cx.faint(),
        )
    });
    super::section(frame, area, cx, cx.t("Observer", "观察员"), note);
    let offset = if area.height < 9 { 1 } else { 2 };
    let body = Rect::new(
        area.x + 1,
        area.y + offset,
        area.width.saturating_sub(2),
        area.height.saturating_sub(offset),
    );
    if reports.is_empty() {
        let text = if cx.state.no_verify {
            cx.t(
                "The observer will report on solver progress.",
                "观察员将汇报两路求解进展。",
            )
        } else {
            cx.t(
                "The observer will report on the solvers, model binding and proof progress.",
                "观察员将汇报求解、模型绑定和证明进展。",
            )
        };
        frame.render_widget(
            Paragraph::new(Line::styled(text, cx.faint())).wrap(Wrap { trim: true }),
            body,
        );
        return;
    }
    let width = body.width.saturating_sub(9).max(10) as usize;
    let mut lines: Vec<Line> = Vec::new();
    for (index, (ms, text)) in reports.iter().rev().enumerate() {
        let newest = index == 0;
        let style = if newest { cx.fg() } else { cx.muted() };
        let mut block = Vec::new();
        for paragraph in text.lines().filter(|l| !l.trim().is_empty()) {
            for row in word_wrap(paragraph.trim(), width) {
                let prefix = if block.is_empty() {
                    Span::styled(
                        format!("{:>7}  ", format::clock(*ms)),
                        Style::new().fg(if newest { cx.p.rift } else { cx.p.faint }),
                    )
                } else {
                    Span::raw(" ".repeat(9))
                };
                block.push(Line::from(vec![prefix, Span::styled(row, style)]));
            }
        }
        if !newest && lines.len() + block.len() > body.height as usize {
            break;
        }
        lines.extend(block);
        lines.push(Line::default());
    }
    lines.truncate(body.height as usize);
    frame.render_widget(Paragraph::new(lines), body);
}

/// Wraps at spaces for Latin text and at any character for CJK, by display width.
fn word_wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    // Tokens: runs of non-space narrow characters, single spaces, or single wide characters.
    let mut tokens: Vec<String> = Vec::new();
    for ch in text.chars() {
        let wide = UnicodeWidthStr::width(ch.encode_utf8(&mut [0; 4]) as &str) > 1;
        match tokens.last_mut() {
            Some(last)
                if !wide
                    && ch != ' '
                    && !last.ends_with(' ')
                    && last.chars().all(|c| {
                        UnicodeWidthStr::width(c.encode_utf8(&mut [0; 4]) as &str) <= 1
                    }) =>
            {
                last.push(ch)
            }
            _ => tokens.push(ch.to_string()),
        }
    }
    let mut rows = Vec::new();
    let mut row = String::new();
    for token in tokens {
        let fits =
            UnicodeWidthStr::width(row.as_str()) + UnicodeWidthStr::width(token.as_str()) <= width;
        if !fits && !row.trim().is_empty() {
            rows.push(row.trim_end().to_owned());
            row.clear();
        }
        if row.is_empty() && token == " " {
            continue;
        }
        let mut token = token;
        // A single word longer than the row is split.
        while UnicodeWidthStr::width(token.as_str()) > width {
            let cut: String = token.chars().take(width).collect();
            token = token.chars().skip(width).collect();
            rows.push(cut);
        }
        row.push_str(&token);
    }
    if !row.trim().is_empty() {
        rows.push(row.trim_end().to_owned());
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::word_wrap;

    #[test]
    fn wrapping_keeps_latin_words_whole_and_breaks_cjk_anywhere() {
        assert_eq!(
            word_wrap("Adaptive is checking the bounds", 12),
            ["Adaptive is", "checking the", "bounds"]
        );
        assert_eq!(
            word_wrap("可行解已核验通过", 6),
            ["可行解", "已核验", "通过"]
        );
        assert_eq!(word_wrap("由 Adaptive 提交", 8), ["由", "Adaptive", "提交"]);
    }
}
