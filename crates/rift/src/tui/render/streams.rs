//! Scrollable streams: the event timeline, agent activity, solver log and reports.

use super::{
    super::feed::{Activity, ActivityKind, Entry, Mark, Severity, Who},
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

/// Draws bottom-anchored lines with the app's scroll offset (rows up from the end).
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
    let offset = if cx.app.follow { 0 } else { cx.app.scroll };
    let end = lines
        .len()
        .saturating_sub(offset.min(lines.len().saturating_sub(height)));
    let start = end.saturating_sub(height);
    let visible: Vec<Line> = lines.into_iter().skip(start).take(end - start).collect();
    frame.render_widget(Paragraph::new(visible), area);
    if !cx.app.follow && area.width > 12 {
        let tag = Line::styled(
            cx.t(" ⏸ scrolled ", " ⏸ 已暂停跟随 "),
            Style::new().fg(cx.p.warning),
        )
        .right_aligned();
        frame.render_widget(
            Paragraph::new(tag),
            Rect::new(area.x, area.bottom() - 1, area.width, 1),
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

/// Folds runs of same-key entries (replay keeps them apart so it can seek).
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
        Mark::Rejected | Mark::Revoked | Mark::Feedback | Mark::Stop | Mark::Done | Mark::Exit => {
            true
        }
        Mark::Start => entry.who != Who::Controller && entry.severity != Severity::Quiet,
        Mark::Status | Mark::Report => false,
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

fn activity_lines(cx: &Ctx<'_>, activity: &Activity, origin: Option<u64>) -> Vec<Line<'static>> {
    let p = cx.p;
    let at = activity
        .started_ms
        .zip(origin)
        .map(|(start, origin)| format::clock(start.saturating_sub(origin)))
        .unwrap_or_default();
    let time = Span::styled(format!("{at:>8} "), cx.faint());
    let duration = match (activity.started_ms, activity.finished_ms) {
        (Some(start), Some(end)) if end > start => format::span(end - start),
        _ => String::new(),
    };
    match &activity.kind {
        ActivityKind::Message => {
            let mut lines = Vec::new();
            for (index, text) in activity
                .text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .enumerate()
            {
                lines.push(Line::from(vec![
                    if index == 0 {
                        time.clone()
                    } else {
                        Span::raw(" ".repeat(9))
                    },
                    Span::styled("│ ", Style::new().fg(p.rift)),
                    Span::styled(text.to_owned(), cx.fg()),
                ]));
            }
            lines
        }
        ActivityKind::Command {
            command,
            exit,
            output,
        } => {
            let (status, color) = match (activity.running, exit) {
                (true, _) => (cx.t("running", "运行中").to_owned(), p.rift),
                (false, Some(0)) => (format!("✓ {duration}"), p.ok),
                (false, Some(code)) => (format!("✗ exit {code} · {duration}"), p.error),
                (false, None) => (duration.clone(), p.muted),
            };
            let mut lines = Vec::new();
            for (index, text) in command.lines().take(6).enumerate() {
                let mut spans = vec![
                    if index == 0 {
                        time.clone()
                    } else {
                        Span::raw(" ".repeat(9))
                    },
                    Span::styled(
                        if index == 0 { "$ " } else { "  " },
                        Style::new().fg(p.rift),
                    ),
                    Span::styled(text.to_owned(), cx.fg().add_modifier(Modifier::BOLD)),
                ];
                if index == 0 {
                    spans.push(Span::styled(format!("   {status}"), Style::new().fg(color)));
                }
                lines.push(Line::from(spans));
            }
            let tail: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
            let keep = if activity.running { 6 } else { 3 };
            for text in &tail[tail.len().saturating_sub(keep)..] {
                lines.push(Line::from(vec![
                    Span::raw(" ".repeat(11)),
                    Span::styled(format!("┊ {text}"), cx.faint()),
                ]));
            }
            lines
        }
        ActivityKind::Files(files) => vec![Line::from(vec![
            time,
            Span::styled("✎ ", Style::new().fg(p.rift)),
            Span::styled(files.join("  "), cx.muted()),
        ])],
        ActivityKind::Thinking => vec![Line::from(vec![
            time,
            Span::styled(
                if activity.running {
                    cx.t("… thinking", "… 思考中").to_owned()
                } else {
                    format!("… {} {duration}", cx.t("thought for", "思考了"))
                },
                cx.faint().add_modifier(Modifier::ITALIC),
            ),
        ])],
        ActivityKind::Error => vec![Line::from(vec![
            time,
            Span::styled(format!("! {}", activity.text), Style::new().fg(p.warning)),
        ])],
        ActivityKind::Turn => vec![Line::from(vec![
            time,
            Span::styled(
                format!("── {} {} ──", cx.t("turn", "轮次"), activity.text),
                cx.faint(),
            ),
        ])],
    }
}

pub fn adaptive(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let transcript = &cx.app.feeds.transcript;
    let note = Line::styled(
        format!(
            "{} {}  ·  {} tok",
            transcript.commands(),
            cx.t("commands", "条命令"),
            format::tokens(cx.state.statistics.adaptive_tokens)
        ),
        cx.faint(),
    );
    super::section(
        frame,
        area,
        cx,
        cx.t("Adaptive · agent activity", "自适应 · Agent 活动"),
        note,
    );
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    let lines: Vec<Line> = transcript
        .items
        .iter()
        .flat_map(|item| activity_lines(cx, item, transcript.origin))
        .collect();
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(
                cx.t("  The agent has not started yet.", "  Agent 尚未开始。"),
                cx.faint(),
            )),
            body,
        );
        return;
    }
    scrolled(frame, body, cx, lines, true);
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
                cx.t("  No solver output yet.", "  尚无求解器输出。"),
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
    // Replays read reports from the journal.
    cx.app
        .feeds
        .entries()
        .filter(|e| e.mark == Mark::Report)
        .map(|e| (e.ms, e.text.clone()))
        .collect()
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

/// The newest report as a short strip on the overview.
pub fn observer_strip(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let reports = reports(cx);
    let note = reports.last().map_or_else(Line::default, |(ms, _)| {
        Line::styled(
            cx.app
                .lang
                .ago(&format::span(cx.elapsed.saturating_sub(*ms))),
            cx.faint(),
        )
    });
    super::rule(frame, Rect::new(area.x, area.y, area.width, 1), cx);
    let inner = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    super::section(frame, inner, cx, cx.t("Observer", "观察员"), note);
    let body = Rect::new(
        inner.x + 2,
        inner.y + 1,
        inner.width.saturating_sub(4),
        inner.height.saturating_sub(1),
    );
    let text = reports.last().map_or_else(
        || cx.t("No report yet.", "尚无汇报。").to_owned(),
        |(_, text)| text.split_whitespace().collect::<Vec<_>>().join(" "),
    );
    frame.render_widget(
        Paragraph::new(Line::styled(text, cx.muted())).wrap(Wrap { trim: true }),
        body,
    );
}
