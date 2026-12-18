//! Baseline, Adaptive and Verifier activity.

use super::{
    super::{
        app::{ADAPTIVE_DUAL, ADAPTIVE_PRIMAL, BASELINE_DUAL, BASELINE_PRIMAL, last_change},
        feed::{Mark, Who},
    },
    Ctx, format,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::{
    event::{ExpansionStatus, Lane},
    state::{LaneState, LaneStatus, SessionPhase},
};
use unicode_width::UnicodeWidthStr;

pub fn cards(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, columns: bool) {
    let area = if columns {
        let [solvers, seam, proof] = Layout::horizontal([
            Constraint::Fill(2),
            Constraint::Length(5),
            Constraint::Fill(1),
        ])
        .areas(area);
        draw_seam(frame, seam, cx);
        verifier(frame, proof, cx);
        solvers
    } else {
        area
    };
    let [old, seam, new] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(5),
        Constraint::Fill(1),
    ])
    .areas(area);
    card(frame, inset(old), cx, Lane::Baseline);
    draw_seam(frame, seam, cx);
    card(frame, inset(new), cx, Lane::Adaptive);
}

fn inset(area: Rect) -> Rect {
    Rect::new(
        area.x + 1,
        area.y,
        area.width.saturating_sub(1),
        area.height,
    )
}

fn draw_seam(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    // A slash that drifts right as it descends, broken once, like the mark.
    let lines: Vec<Line> = (0..area.height)
        .map(|row| {
            let offset = (row as usize).min(area.width.saturating_sub(1) as usize);
            let glyph = if row == area.height / 2 { "╲" } else { "╱" };
            Line::from(vec![
                Span::raw(" ".repeat(offset.saturating_sub(row as usize / 2))),
                Span::styled(
                    glyph,
                    Style::new().fg(cx.p.rift).add_modifier(Modifier::BOLD),
                ),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn lane_state<'a>(cx: &'a Ctx<'_>, lane: Lane) -> &'a LaneState {
    match lane {
        Lane::Baseline => &cx.state.baseline,
        Lane::Adaptive => &cx.state.adaptive,
    }
}

fn status_color(cx: &Ctx<'_>, status: LaneStatus, accent: Color) -> Color {
    match status {
        LaneStatus::Running => accent,
        LaneStatus::Starting => cx.p.muted,
        LaneStatus::Completed => cx.p.ok,
        LaneStatus::Cancelled => cx.p.faint,
        LaneStatus::Failed => cx.p.error,
        LaneStatus::ResourceLimited => cx.p.warning,
    }
}

fn card(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, lane: Lane) {
    let p = cx.p;
    let state = lane_state(cx, lane);
    let (accent, title, tagline, engine) = match lane {
        Lane::Baseline => (
            p.old,
            cx.t("Baseline", "基线"),
            cx.t("fixed algorithm", "既定算法"),
            cx.app.info.baseline.clone(),
        ),
        Lane::Adaptive => (
            p.rift,
            cx.t("Adaptive", "自适应"),
            if cx.state.finishes.solve_ms.is_some() {
                cx.t("solve ✓", "求解 ✓")
            } else {
                "Agent 1"
            },
            cx.state
                .adaptive_model
                .clone()
                .or_else(|| cx.app.info.agent.clone())
                .unwrap_or_else(|| "Codex".into()),
        ),
    };
    let bold = Modifier::BOLD;
    let color = status_color(cx, state.status, accent);
    let title = super::spaced(title);
    let note = format!("   {tagline} · {engine}");
    let note = if title.width() + note.width() <= area.width as usize {
        note
    } else if lane == Lane::Baseline {
        format!("   {engine}")
    } else {
        format!("   {tagline}")
    };
    let mut lines = vec![Line::from(vec![
        Span::styled(title, Style::new().fg(accent).add_modifier(bold)),
        Span::styled(note, cx.muted()),
    ])];
    let holds_primal = cx
        .state
        .effective
        .primal
        .is_some_and(|x| x.bound.source == lane);
    let holds_dual = cx.state.effective.dual.is_some_and(|x| x.source == lane);
    let star = |held: bool| {
        if held {
            Span::styled(" ★", Style::new().fg(accent))
        } else {
            Span::raw("")
        }
    };
    lines.push(Line::from(vec![
        Span::styled("● ", Style::new().fg(color)),
        Span::styled(
            pad(cx.app.lang.lane_status(state.status), 10),
            Style::new().fg(color),
        ),
        Span::styled(cx.t("P ", "原 "), cx.faint()),
        Span::styled(
            state
                .primal
                .map_or("—".into(), |x| format::value(x.bound.value.get())),
            cx.fg().add_modifier(bold),
        ),
        star(holds_primal),
        Span::styled(cx.t("   D ", "   对 "), cx.faint()),
        Span::styled(
            state
                .dual
                .map_or("—".into(), |x| format::value(x.value.get())),
            Style::new().fg(p.dual).add_modifier(bold),
        ),
        star(holds_dual),
    ]));
    match lane {
        Lane::Baseline => baseline_lines(cx, state, &mut lines),
        Lane::Adaptive => adaptive_lines(cx, &mut lines),
    }
    lines.truncate(area.height as usize);
    frame.render_widget(Paragraph::new(lines), area);
}

fn improvement(cx: &Ctx<'_>, primal: usize, dual: usize) -> Span<'static> {
    let last = [last_change(cx.points, primal), last_change(cx.points, dual)]
        .into_iter()
        .flatten()
        .max();
    Span::styled(
        match last {
            Some(ms) => format!(
                "{} {}",
                cx.t("improved", "最近改进"),
                cx.app
                    .lang
                    .ago(&format::span(cx.elapsed.saturating_sub(ms)))
            ),
            None => cx.t("no bound yet", "尚无界").into(),
        },
        cx.muted(),
    )
}

fn baseline_lines(cx: &Ctx<'_>, state: &LaneState, lines: &mut Vec<Line<'static>>) {
    let native = state
        .exit
        .as_ref()
        .and_then(|exit| exit.native_status.clone().or(exit.detail.clone()))
        .or(state.native_status.clone());
    let latest = cx
        .app
        .feeds
        .baseline
        .0
        .iter()
        .rev()
        .find(|line| !line.trim().is_empty())
        .cloned();
    lines.push(Line::from(vec![
        Span::styled(cx.t("log  ", "日志  "), cx.faint()),
        Span::styled(
            latest.map_or_else(|| "—".into(), |l| l.trim().to_owned()),
            cx.muted(),
        ),
    ]));
    let mut row = vec![improvement(cx, BASELINE_PRIMAL, BASELINE_DUAL)];
    let solutions = cx
        .app
        .feeds
        .entries()
        .filter(|e| e.who == Who::Baseline && e.mark == Mark::Accepted)
        .count();
    if solutions > 0 {
        row.push(Span::styled(
            format!("  ·  {solutions} {}", cx.t("accepted", "次接受")),
            cx.muted(),
        ));
    }
    lines.push(Line::from(row));
    if let Some(native) = native {
        lines.push(Line::from(vec![
            Span::styled(cx.t("native  ", "原生状态  "), cx.faint()),
            Span::styled(native, cx.muted()),
        ]));
    }
}

fn adaptive_lines(cx: &Ctx<'_>, lines: &mut Vec<Line<'static>>) {
    let p = cx.p;
    let transcript = &cx.app.feeds.transcript;
    let label = cx.t("latest  ", "动态  ");
    let mut now_line = vec![Span::styled(label, cx.faint())];
    if transcript.message.trim().is_empty() {
        now_line.push(Span::styled(
            if transcript.thinking {
                cx.t("thinking…", "思考中…")
            } else {
                "—"
            },
            cx.muted().add_modifier(Modifier::ITALIC),
        ));
    } else {
        now_line.push(Span::styled(first(&transcript.message), cx.fg()));
    }
    lines.push(Line::from(now_line));
    lines.push(Line::from(vec![improvement(
        cx,
        ADAPTIVE_PRIMAL,
        ADAPTIVE_DUAL,
    )]));
    let count = |mark| {
        cx.app
            .feeds
            .entries()
            .filter(|e| e.who == Who::Adaptive && e.mark == mark)
            .count()
    };
    let tokens = cx.state.statistics.adaptive_tokens;
    lines.push(Line::from(vec![
        Span::styled(cx.t("claims ", "声明 "), cx.faint()),
        Span::styled(format!("{}", count(Mark::Claim)), cx.fg()),
        Span::styled("  ✓ ", Style::new().fg(p.ok)),
        Span::styled(format!("{}", count(Mark::Accepted)), cx.fg()),
        Span::styled("  ✗ ", Style::new().fg(p.error)),
        Span::styled(format!("{}", count(Mark::Rejected)), cx.fg()),
        Span::styled("  ⟲ ", Style::new().fg(p.warning)),
        Span::styled(format!("{}", count(Mark::Revoked)), cx.fg()),
        Span::styled(format!(" · {} tok", format::tokens(tokens)), cx.muted()),
    ]));
}

pub fn verifier(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let area = inset(area);
    let state = cx.state;
    let transcript = &cx.app.feeds.proof;
    let p = cx.p;
    let stacked = area.height < 5;
    let stopped = state.adaptive.status.has_exited()
        || matches!(
            state.phase,
            SessionPhase::Finalizing | SessionPhase::Finished
        );
    let (status, color) = if let Some(ms) = state.finishes.proof_ms {
        (
            format!(
                "{} {}",
                cx.t("proof reported", "已报告证明完成"),
                format::clock(ms)
            ),
            p.ok,
        )
    } else if stopped {
        (cx.t("no finish signal", "未收到完成信号").into(), p.warning)
    } else if state.proof_model.is_none() {
        (cx.t("starting", "启动中").into(), p.muted)
    } else if transcript.thinking {
        (cx.t("thinking", "思考中").into(), p.verifier)
    } else {
        (cx.t("running", "运行中").into(), p.verifier)
    };
    let name = cx.t("Verifier", "验证者");
    let mut title = vec![Span::styled(
        if stacked && area.width < 80 {
            name.into()
        } else {
            super::spaced(name)
        },
        Style::new().fg(p.verifier).add_modifier(Modifier::BOLD),
    )];
    let agent = Span::styled("   Agent 2", cx.muted());
    let model = state
        .proof_model
        .as_deref()
        .or(cx.app.info.agent.as_deref())
        .unwrap_or("Codex");
    let status = Span::styled(format!("● {status}"), Style::new().fg(color));
    let usage = Span::styled(
        format!("   {} tok", format::tokens(state.statistics.proof_tokens)),
        cx.muted(),
    );
    let mut lines = Vec::new();
    if stacked {
        if area.width >= 60 {
            title.push(agent);
        }
        title.extend([Span::raw("   "), status, usage]);
        if area.width >= 76 {
            title.push(Span::styled(format!("   · {model}"), cx.muted()));
        }
        lines.push(Line::from(title));
    } else {
        title.extend([agent, Span::styled(format!(" · {model}"), cx.muted())]);
        lines.push(Line::from(title));
        lines.push(Line::from(vec![status, usage]));
    }
    let check = match state.expansion {
        Some(check) => {
            let (label, color) = match check.status {
                ExpansionStatus::Checking if stopped => (cx.t("no result", "未返回结果"), p.muted),
                ExpansionStatus::Checking => (cx.t("checking", "核对中"), p.verifier),
                ExpansionStatus::Passed => (cx.t("matched", "一致"), p.ok),
                ExpansionStatus::Failed => (cx.t("failed", "未通过"), p.warning),
            };
            Line::from(vec![
                Span::styled(
                    format!(
                        "{} #{}  ",
                        cx.t("MPS expansion", "MPS 展开核对"),
                        check.revision
                    ),
                    cx.muted(),
                ),
                Span::styled(label, Style::new().fg(color)),
            ])
        }
        None => Line::styled(
            cx.t("MPS expansion · no submission", "MPS 展开核对 · 尚未送检"),
            cx.muted(),
        ),
    };
    lines.push(check);
    let body = Rect::new(
        area.x,
        area.y + lines.len() as u16,
        area.width,
        area.height.saturating_sub(lines.len() as u16),
    );
    frame.render_widget(Paragraph::new(lines), area);
    if !transcript.message.trim().is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(first(&transcript.message), cx.fg()))
                .wrap(ratatui::widgets::Wrap { trim: true }),
            body,
        );
    }
}

fn first(text: &str) -> String {
    super::super::feed::first_line(text, 200)
}

/// One line per lane for narrow screens.
pub fn compact(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let p = cx.p;
    let lines: Vec<Line> = [(Lane::Baseline, p.old), (Lane::Adaptive, p.rift)]
        .into_iter()
        .map(|(lane, accent)| {
            let state = lane_state(cx, lane);
            let color = status_color(cx, state.status, accent);
            let mut row = vec![
                Span::styled(
                    format!(" {}", pad(cx.app.lang.lane(lane), 9)),
                    Style::new().fg(accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled("● ", Style::new().fg(color)),
                Span::styled(
                    pad(
                        cx.app.lang.lane_status(state.status),
                        if area.width < 50 { 6 } else { 10 },
                    ),
                    Style::new().fg(color),
                ),
                Span::styled(
                    format!(
                        " P {}  D {}",
                        state
                            .primal
                            .map_or("—".into(), |x| format::value(x.bound.value.get())),
                        state
                            .dual
                            .map_or("—".into(), |x| format::value(x.value.get()))
                    ),
                    cx.fg(),
                ),
            ];
            if lane == Lane::Adaptive {
                if cx.state.finishes.solve_ms.is_some() {
                    row.push(Span::styled(
                        cx.t("  solve ✓", "  求解 ✓"),
                        Style::new().fg(p.ok),
                    ));
                }
                row.push(Span::styled(
                    format!("   {}", first(&cx.app.feeds.transcript.message)),
                    cx.muted(),
                ));
            }
            Line::from(row)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn pad(text: &str, width: usize) -> String {
    let used = text.width();
    format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}
