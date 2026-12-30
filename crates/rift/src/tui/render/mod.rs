//! Live solver, agent and verification progress.

pub mod format;
mod header;
mod lanes;
mod overlay;
mod plot;
mod progress;
mod proof;
mod rift;
pub(crate) use rift::gap_text;
mod streams;

use super::{
    app::{App, Point, View},
    interaction::Interaction,
    theme::Palette,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use rift_core::state::{SessionPhase, SolveSnapshot};
use unicode_width::UnicodeWidthStr;

pub struct Ctx<'a> {
    pub app: &'a App,
    pub state: &'a SolveSnapshot,
    pub points: &'a [Point],
    pub elapsed: u64,
    pub p: Palette,
    pub bounds: rift_core::display::DisplayBounds,
}

impl Ctx<'_> {
    pub fn t(&self, en: &'static str, zh: &'static str) -> &'static str {
        self.app.lang.pick(en, zh)
    }

    pub fn fg(&self) -> Style {
        Style::new().fg(self.p.foreground)
    }

    pub fn muted(&self) -> Style {
        Style::new().fg(self.p.muted)
    }

    pub fn faint(&self) -> Style {
        Style::new().fg(self.p.faint)
    }

    pub fn label(&self) -> Style {
        Style::new().fg(self.p.muted).add_modifier(Modifier::BOLD)
    }

    pub fn spent(&self) -> u64 {
        self.elapsed.min(self.app.info.time_limit_ms)
    }
}

pub fn draw(
    frame: &mut Frame<'_>,
    app: &App,
    state: &SolveSnapshot,
    points: &[Point],
    elapsed: u64,
) {
    let p = Palette::from(app.mode);
    let cx = Ctx {
        app,
        state,
        points,
        elapsed,
        bounds: state.display_bounds(),
        p,
    };
    let area = frame.area();
    frame.render_widget(
        Block::new().style(Style::new().bg(p.background).fg(p.foreground)),
        area,
    );
    if area.width < 40 || area.height < 12 {
        tiny(frame, area, &cx);
        if app.interaction == Interaction::Confirm {
            overlay::confirm(frame, area, &cx);
        }
        return;
    }
    let [top, body, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    header::draw(frame, top, &cx);
    let splash = state.phase == SessionPhase::Preparing && app.view == View::Overview;
    if splash {
        overlay::splash(frame, body, &cx);
    } else {
        match app.view {
            View::Overview => overview(frame, body, &cx),
            View::Proof => proof::draw(frame, body, &cx),
            View::Baseline => streams::baseline(frame, body, &cx),
            View::Observer if app.replay.is_some() => {
                streams::details(
                    frame,
                    body,
                    &cx,
                    cx.t("Case notes", "案例讲解"),
                    super::demo::notes(&cx),
                );
            }
            View::Observer => streams::observer(frame, body, &cx),
            View::Timeline => streams::timeline(frame, body, &cx, true),
        }
    }
    footer_bar(frame, footer, &cx);
    if app.interaction == Interaction::Confirm {
        overlay::confirm(frame, body, &cx);
    } else if app.help {
        overlay::help(frame, body, &cx);
    }
}

fn overview(frame: &mut Frame<'_>, a: Rect, cx: &Ctx<'_>) {
    let demo = cx.app.replay.is_some();
    let height = a.height;
    let lane_rows = if height >= 12 { 3 } else { 2 };
    let guide_rows = if demo {
        if height >= 14 { 3 } else { 2 }
    } else {
        0
    };
    let line_rows = u16::from(height >= 14);
    let extra = height.saturating_sub(3 + lane_rows + 2 + guide_rows + line_rows);
    let graph = if extra >= 5 {
        (extra * 2 / 3).max(5).min(extra).min(16)
    } else {
        0
    };
    let layout = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(graph),
        Constraint::Length(line_rows),
        Constraint::Length(lane_rows),
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(guide_rows),
    ]);
    let [metrics, chart, separator, lanes, proof, mut rest, guide] = layout.areas(a);
    rift::draw(frame, metrics, cx);
    let inset = |r: Rect| Rect {
        x: r.x + 1,
        width: r.width.saturating_sub(2),
        ..r
    };
    if graph > 0 {
        let gap = u16::from(graph >= 8);
        plot::draw(
            frame,
            inset(Rect {
                y: chart.y + gap,
                height: chart.height - gap,
                ..chart
            }),
            cx,
        );
    }
    rule(frame, separator, cx);
    lanes::draw(frame, inset(lanes), cx);
    progress::draw(frame, inset(proof), cx);
    if rest.height >= 5 {
        rule(frame, rest, cx);
        rest.y += 1;
        rest.height -= 1;
    }
    if !demo && rest.height > 2 && !cx.app.feeds.transcript.message.is_empty() {
        let activity = Line::from(vec![
            Span::styled(cx.t(" Agent   ", " Agent   "), Style::new().fg(cx.p.rift)),
            Span::styled(
                super::feed::first_line(&cx.app.feeds.transcript.message, 250),
                cx.muted(),
            ),
        ]);
        frame.render_widget(Paragraph::new(activity), Rect { height: 1, ..rest });
        rest.y += 1;
        rest.height -= 1;
    }
    if cx.app.info.observer && rest.width >= 99 && rest.height >= 4 {
        let [observer, _, timeline] = Layout::horizontal([
            Constraint::Percentage(48),
            Constraint::Length(2),
            Constraint::Fill(1),
        ])
        .areas(rest);
        streams::observer_panel(frame, observer, cx);
        streams::timeline(frame, timeline, cx, false);
    } else {
        streams::timeline(frame, rest, cx, false);
    }
    if let Some(playback) = cx.app.replay {
        frame.render_widget(Block::new().style(Style::new().bg(cx.p.surface)), guide);
        let label = if guide.height > 2 && guide.width < 58 {
            playback.label(cx.app.lang)
        } else if guide.height > 2 {
            format!(
                "{}  {}   ·   {:.3} s",
                cx.t("CASE NOTES", "案例讲解"),
                playback.label(cx.app.lang),
                cx.elapsed as f64 / 1000.
            )
        } else {
            String::new()
        };
        let mut text = Vec::new();
        if !label.is_empty() {
            text.push(Line::styled(
                label,
                Style::new().fg(cx.p.rift).add_modifier(Modifier::BOLD),
            ));
        }
        let compact = guide.width < 58;
        text.push(Line::styled(playback.guide(cx.app.lang, compact), cx.fg()));
        if compact {
            text.push(Line::styled(
                cx.t("2 Case notes  ·  5 Proof", "2 案例讲解  ·  5 证明详情"),
                cx.muted(),
            ));
        }
        frame.render_widget(
            Paragraph::new(text).wrap(ratatui::widgets::Wrap { trim: true }),
            inset(guide),
        );
    }
}

/// A hairline rule broken once by the rift's slash.
pub fn rule(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let at = (area.width as usize * 3 / 5).min(area.width as usize - 1);
    let line = Line::from(vec![
        Span::styled("─".repeat(at), Style::new().fg(cx.p.hairline)),
        Span::styled("╱", Style::new().fg(cx.p.rift)),
        Span::styled(
            "─".repeat(area.width as usize - at - 1),
            Style::new().fg(cx.p.hairline),
        ),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

/// A section label in small caps with an optional right-hand note.
pub fn section(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>, title: &str, note: Line<'_>) {
    if area.height == 0 {
        return;
    }
    let row = Rect::new(area.x, area.y, area.width, 1);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("▍", Style::new().fg(cx.p.rift)),
            Span::styled(spaced(title), cx.label()),
        ])),
        row,
    );
    let title_width = spaced(title).width() as u16 + 3;
    if note.width() as u16 + title_width <= area.width {
        frame.render_widget(Paragraph::new(note.right_aligned()), row);
    }
}

/// Letter-spaced caps for Latin labels; CJK is left as is.
pub fn spaced(text: &str) -> String {
    if text.is_ascii() {
        text.to_uppercase()
            .chars()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(" ")
            .replace("   ", "  ")
    } else {
        text.into()
    }
}

fn footer_bar(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let mut names = cx.app.lang.views();
    let replay = cx.app.replay;
    if replay.is_some() {
        names[1] = cx.t("Notes", "讲解");
    }
    let keys = if let Some(play) = replay {
        if area.width >= 110 {
            format!(
                " Space {}  ← → {}  +/- {}  ? {}  Q {} ",
                play.action(cx.app.lang),
                cx.t("Step", "分步"),
                cx.t("Speed", "变速"),
                cx.t("Help", "帮助"),
                cx.t("Exit", "退出")
            )
        } else {
            format!(
                " Space {}  ← →  +/-  ?  Q {} ",
                play.action(cx.app.lang),
                cx.t("Exit", "退出")
            )
        }
    } else if cx.app.interaction == Interaction::Saved {
        cx.t(" T Theme  ? Help  Q Exit ", " T 主题  ? 帮助  Q 退出 ")
            .into()
    } else {
        cx.t(" T Theme  ? Help  Q Cancel ", " T 主题  ? 帮助  Q 取消 ")
            .into()
    };
    let keys = if area.width < 60 {
        if replay.is_some() {
            cx.t(" Space ← → +/- ? Q Exit", " 空格 ← → +/- ? Q 退出")
                .into()
        } else if cx.app.interaction == Interaction::Saved {
            cx.t(" ? Help  Q Exit", " ? 帮助  Q 退出").into()
        } else {
            cx.t(" ? Help  Q Cancel", " ? 帮助  Q 取消").into()
        }
    } else {
        keys
    };
    let keys = if let Some(msg) = action_hint(cx) {
        Line::styled(msg, Style::new().fg(cx.p.warning))
    } else if cx.app.feeds.clipped().next().is_some() {
        let action = if replay.is_some() || cx.app.interaction == Interaction::Saved {
            cx.t("Q Exit", "Q 退出")
        } else {
            cx.t("Q Cancel", "Q 取消")
        };
        Line::styled(
            format!(" {}  {action} ", cx.t("Clipped · 5", "截断 · 5")),
            Style::new().fg(cx.p.warning),
        )
    } else {
        Line::styled(keys, cx.muted())
    };
    let used = names.iter().map(|s| s.width() + 4).sum::<usize>();
    let available = (area.width as usize).saturating_sub(keys.width());
    let mut spans = Vec::new();
    for (i, view) in View::ALL.iter().enumerate() {
        let active = *view == cx.app.view;
        let name = if used <= available || active && available > 24 {
            names[i]
        } else {
            ""
        };
        let label = if name.is_empty() {
            format!(" {} ", i + 1)
        } else {
            format!(" {} {name} ", i + 1)
        };
        spans.push(Span::styled(
            label,
            if active {
                Style::new()
                    .fg(cx.p.background)
                    .bg(cx.p.rift)
                    .add_modifier(Modifier::BOLD)
            } else {
                cx.muted()
            },
        ));
    }
    let tabs = Rect {
        width: available as u16,
        ..area
    };
    frame.render_widget(Paragraph::new(Line::from(spans)), tabs);
    frame.render_widget(Paragraph::new(keys.right_aligned()), area);
}

fn action_hint(cx: &Ctx<'_>) -> Option<&'static str> {
    match cx.app.interaction {
        Interaction::Confirm => Some(cx.t(" Enter Stop  Esc Back ", " Enter 停止  Esc 继续 ")),
        Interaction::Stopping => Some(cx.t(" Stopping… ", " 正在停止… ")),
        Interaction::Saving => Some(cx.t(" Saving results… ", " 正在保存结果… ")),
        _ => None,
    }
}

fn tiny(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let (decision, color) = proof::decision(cx);
    let action = if let Some(msg) = action_hint(cx) {
        msg
    } else if cx.app.replay.is_some() || cx.app.interaction == Interaction::Saved {
        cx.t("Q exit", "Q 退出")
    } else {
        cx.t("Q cancel", "Q 取消")
    };
    let title = if cx.app.replay.is_some() {
        cx.t("RIFT / REPLAY", "RIFT / 回放")
    } else {
        "RIFT"
    };
    let mut lines = vec![
        Line::styled(format!("{title}   {action}"), cx.label()),
        Line::styled(decision, Style::new().fg(color)),
        Line::styled(format!("Gap  {}", rift::gap_text(cx.bounds.gap)), cx.fg()),
        Line::styled(
            format!("{}  {}", header::status(cx).0, format::clock(cx.spent())),
            cx.fg(),
        ),
    ];
    if let Some(line) = lanes::recovery_line(cx, true) {
        lines.push(line);
    }
    if cx.app.replay.is_some() {
        lines.push(Line::styled(
            cx.t("Space  ← →  +/-", "空格  ← →  +/-"),
            cx.muted(),
        ));
    }
    frame.render_widget(Paragraph::new(lines), area)
}

#[cfg(test)]
pub(super) mod tests;
