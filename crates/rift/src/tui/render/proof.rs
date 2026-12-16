use super::{Ctx, format, streams};
use crate::tui::proof::{Entry, Kind, reuse, target};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::proof::{Basis, ProofStatus};

/// Only the Controller's frozen receipt can turn the heading green.
fn status(cx: &Ctx<'_>) -> (String, Color, String) {
    let state = cx.state;
    let feed = &cx.app.proof;
    let lang = cx.app.lang;
    let sense = state.objective_sense;
    let p = cx.p;
    if let Some(end) = &state.termination {
        if end.basis == Basis::Verift
            && state.proof.status == ProofStatus::Verified
            && let Some(r) = &state.proof.evidence
        {
            return (
                cx.t("VERIFT verified", "VERIFT 正式核验通过").into(),
                p.ok,
                format!(
                    "{} · {}{}",
                    target(lang, sense, r.proved.as_deref()),
                    r.level,
                    reuse(lang, &r.dependencies)
                ),
            );
        }
        let result = if state.proof.status == ProofStatus::NotRequired {
            cx.t("Baseline concluded", "Baseline 已结案")
        } else {
            cx.t("Ended without certification", "已结束，未获认证")
        };
        return (result.into(), p.muted, String::new());
    }
    if let Some(label) = feed.pending.values().next() {
        return (
            cx.t("Formal check", "正式核验中").into(),
            p.rift,
            label.clone(),
        );
    }
    let (label, color) = match feed.exit {
        Some(true) => (cx.t("Unavailable", "进程不可用"), p.warning),
        Some(false) => (cx.t("Research ended", "研究已结束"), p.muted),
        None if feed.entries.is_empty() => (cx.t("Starting", "启动中"), p.muted),
        None => (cx.t("Researching", "研究中"), p.dual),
    };
    let goal = state
        .proof
        .goal
        .as_ref()
        .map(|g| {
            format!(
                "G{} · {}",
                g.id,
                target(lang, sense, g.requested.as_deref())
            )
        })
        .unwrap_or_default();
    (label.into(), color, goal)
}

fn lines(cx: &Ctx<'_>, entry: &Entry, width: usize) -> Vec<Line<'static>> {
    let (prefix, color) = match entry.kind {
        Kind::Note => ("", cx.p.foreground),
        Kind::Review => (cx.t("Review · ", "论证复核 · "), cx.p.warning),
        Kind::Host => ("", cx.p.dual),
        Kind::Draft => ("", cx.p.muted),
        Kind::Warning => ("", cx.p.warning),
        Kind::Passed => ("", cx.p.ok),
    };
    let time = format::clock(entry.ms);
    let indent = time.len() + 2;
    streams::word_wrap(
        &format!("{prefix}{}", entry.text),
        width.saturating_sub(indent),
    )
    .into_iter()
    .enumerate()
    .map(|(i, row)| {
        Line::from(vec![
            Span::styled(
                if i == 0 {
                    format!("{time}  ")
                } else {
                    " ".repeat(indent)
                },
                cx.faint(),
            ),
            Span::styled(row, Style::new().fg(color)),
        ])
    })
    .collect()
}

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, full: bool) {
    if area.height == 0 {
        return;
    }
    let (label, color, detail) = status(cx);
    let title = cx.t("Proof", "Proof · 证明");
    let mut note = Line::styled(label, Style::new().fg(color));
    let tokens = cx.state.proof_token_usage.total();
    if tokens > 0 && area.width as usize > note.width() + 34 {
        note.push_span(Span::styled(
            format!("  ·  {} tokens", format::tokens(tokens)),
            cx.faint(),
        ));
    }
    super::section(frame, area, cx, title, note);
    let mut body = Rect::new(
        area.x + 1,
        area.y + 1,
        area.width.saturating_sub(2),
        area.height - 1,
    );
    if !detail.is_empty() && body.height > 0 {
        frame.render_widget(Paragraph::new(Line::styled(detail, cx.fg().bold())), body);
        body.y += 1;
        body.height -= 1;
    }
    let entries = &cx.app.proof.entries;
    if body.height == 0 || entries.is_empty() {
        return;
    }
    let width = body.width as usize;
    if full {
        let log = entries
            .iter()
            .flat_map(|entry| lines(cx, entry, width))
            .collect();
        streams::scrolled(frame, body, cx, log, false);
        return;
    }
    // Keep the latest explanation across draft bursts. Earlier hypotheses
    // and superseded plans are available in the chronological detail view.
    let mut shown = Vec::new();
    let mut has_message = cx.state.termination.is_some();
    let room = body.height as usize;
    for entry in entries.iter().rev() {
        let message = matches!(entry.kind, Kind::Note | Kind::Review);
        if message && has_message || !message && !has_message && !shown.is_empty() {
            continue;
        }
        let block = lines(cx, entry, width.saturating_sub(1));
        if block.len() + shown.len() > room {
            if has_message && !shown.is_empty() {
                break;
            }
            shown.extend(block.into_iter().take(room - shown.len()));
            if let Some(last) = shown.last_mut() {
                last.push_span(Span::styled("…", cx.faint()));
            }
            break;
        }
        shown.extend(block);
        has_message |= message;
        if shown.len() == room {
            break;
        }
    }
    frame.render_widget(Paragraph::new(shown), body);
}
