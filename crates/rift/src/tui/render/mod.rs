//! Drawing. The screen is organised around the rift between the native solver lane
//! (the old paradigm) and the agent lane (the new one).

pub mod format;
mod header;
mod lanes;
mod overlay;
mod proof;
mod rift;
mod streams;

use super::{
    app::{App, Point, View},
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

pub struct Ctx<'a> {
    pub app: &'a App,
    pub state: &'a SolveSnapshot,
    pub points: &'a [Point],
    pub elapsed: u64,
    pub p: Palette,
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
        p,
    };
    let area = frame.area();
    frame.render_widget(
        Block::new().style(Style::new().bg(p.background).fg(p.foreground)),
        area,
    );
    if area.width < 40 || area.height < 12 {
        tiny(frame, area, &cx);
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
            View::Baseline => streams::baseline(frame, body, &cx),
            View::Observer => streams::observer(frame, body, &cx),
            View::Timeline => streams::timeline(frame, body, &cx, true),
            View::Proof => proof::draw(frame, body, &cx, true),
        }
    }
    footer_bar(frame, footer, &cx);
    if app.help {
        overlay::help(frame, body, &cx);
    }
}

fn overview(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let wide = area.width >= 110;
    let medium = area.width >= 80 && area.height >= 23;
    let lane_height = if medium { 6 } else { 2 };
    let [bounds, _, lanes_area, _, rest] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(lane_height),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);
    rift::draw(frame, bounds, cx);
    rule(frame, area_row(area, bounds.bottom()), cx);
    if medium {
        lanes::cards(frame, lanes_area, cx);
    } else {
        lanes::compact(frame, lanes_area, cx);
    }
    rule(frame, area_row(area, lanes_area.bottom()), cx);
    let observer = cx.app.info.observer;
    if wide {
        let [left, _, right] = Layout::horizontal([
            Constraint::Percentage(53),
            Constraint::Length(2),
            Constraint::Fill(1),
        ])
        .areas(rest);
        if observer {
            streams::observer_panel(frame, left, cx);
            let height = if right.height < 8 {
                right.height
            } else {
                (right.height / 2 + 1).min(10)
            };
            let [progress, timeline] =
                Layout::vertical([Constraint::Length(height), Constraint::Fill(1)]).areas(right);
            proof::draw(frame, progress, cx, false);
            streams::timeline(frame, timeline, cx, false);
        } else {
            proof::draw(frame, left, cx, false);
            streams::timeline(frame, right, cx, false);
        }
    } else {
        let h = rest.height;
        let proof_height = if h < 8 {
            h
        } else if observer {
            (h / 3 + 2).clamp(4, 8)
        } else {
            (h / 2).min(10)
        };
        let remaining = h - proof_height;
        let observer_height = if !observer {
            0
        } else if remaining < 8 {
            remaining
        } else {
            remaining * 3 / 5
        };
        let [progress, panel, timeline] = Layout::vertical([
            Constraint::Length(proof_height),
            Constraint::Length(observer_height),
            Constraint::Fill(1),
        ])
        .areas(rest);
        proof::draw(frame, progress, cx, false);
        streams::observer_panel(frame, panel, cx);
        streams::timeline(frame, timeline, cx, false);
    }
}

fn area_row(area: Rect, y: u16) -> Rect {
    Rect::new(area.x, y, area.width, 1)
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
    let title_width = unicode_width::UnicodeWidthStr::width(spaced(title).as_str()) as u16 + 3;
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
    let compact = area.width < 60;
    let names = if compact && cx.app.lang == super::text::Lang::En {
        ["Main", "Obs", "Base", "Log", "Proof"]
    } else {
        cx.app.lang.views()
    };
    let mut spans = vec![Span::raw(" ")];
    for (index, (view, name)) in View::ALL.iter().zip(names).enumerate() {
        let active = *view == cx.app.view;
        spans.push(Span::styled(
            format!("{}", index + 1),
            if active {
                Style::new().fg(cx.p.background).bg(cx.p.rift)
            } else {
                cx.faint()
            },
        ));
        spans.push(Span::styled(
            if compact {
                format!(" {name} ")
            } else {
                format!(" {name}  ")
            },
            if active {
                Style::new()
                    .fg(cx.p.foreground)
                    .add_modifier(Modifier::BOLD)
            } else {
                cx.muted()
            },
        ));
    }
    let tabs = Line::from(spans);
    let used = tabs.width() as u16;
    frame.render_widget(Paragraph::new(tabs), area);
    let keys = if cx.state.phase == SessionPhase::Finished {
        cx.t(
            "Results saved  ·  ↑↓ scroll  T theme  ? help  Q quit ",
            "结果已保存  ·  ↑↓ 滚动  T 主题  ? 帮助  Q 退出 ",
        )
    } else {
        cx.t(
            "↑↓ scroll  T theme  ? help  Q cancel ",
            "↑↓ 滚动  T 主题  ? 帮助  Q 取消 ",
        )
    };
    let keys = Line::styled(keys, cx.faint());
    if area.width >= used + keys.width() as u16 {
        frame.render_widget(Paragraph::new(keys.right_aligned()), area);
    }
}

fn tiny(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let gap = match cx.state.effective.gap {
        rift_core::bounds::Gap::Finite(g) => format::percent(g.get()),
        rift_core::bounds::Gap::Infinite => "∞".into(),
        rift_core::bounds::Gap::Unknown => "—".into(),
    };
    let action = if cx.state.phase == SessionPhase::Finished {
        cx.t("Q quit", "Q 退出")
    } else {
        cx.t("Q cancel", "Q 取消")
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled("╱ ", Style::new().fg(cx.p.rift)),
                Span::styled("RIFT", cx.fg().add_modifier(Modifier::BOLD)),
            ]),
            Line::styled(format!("gap {gap}"), cx.fg()),
            Line::styled(action, cx.muted()),
        ]),
        area,
    );
}

#[cfg(test)]
mod tests;
