//! Live solver, agent and verification progress.

pub mod format;
mod header;
mod lanes;
mod overlay;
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
        }
    }
    footer_bar(frame, footer, &cx);
    if app.help {
        overlay::help(frame, body, &cx);
    }
}

fn overview(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    let compact = area.width < 80 || area.height < 17;
    let columns = area.width >= 132 && !compact;
    let [bounds, _, cards, binding, _, rest] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(if compact { 2 } else { 5 }),
        Constraint::Length(if columns { 0 } else { 3 }),
        Constraint::Length(u16::from(area.height > 9)),
        Constraint::Fill(1),
    ])
    .areas(area);
    rift::draw(frame, bounds, cx);
    rule(frame, area_row(area, bounds.bottom()), cx);
    if compact {
        lanes::compact(frame, cards, cx);
    } else {
        lanes::cards(frame, cards, cx, columns);
    }
    if !columns {
        lanes::binding(frame, binding, cx);
    }
    if binding.bottom() < area.bottom() {
        rule(frame, area_row(area, binding.bottom()), cx);
    }
    if !cx.app.info.observer {
        streams::timeline(frame, rest, cx, false);
        return;
    }
    let [panel, timeline] = if rest.width >= 112 {
        let [left, _, right] = Layout::horizontal([
            Constraint::Percentage(54),
            Constraint::Length(2),
            Constraint::Fill(1),
        ])
        .areas(rest);
        [left, right]
    } else if rest.height >= 8 {
        Layout::vertical([Constraint::Percentage(60), Constraint::Fill(1)]).areas(rest)
    } else {
        [rest, Rect::default()]
    };
    streams::observer_panel(frame, panel, cx);
    streams::timeline(frame, timeline, cx, false);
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
    let title_width = spaced(title).chars().count() as u16 + 3;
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
    let names = cx.app.lang.views();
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
            format!(" {name}  "),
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
    let mut lines = vec![
        Line::from(vec![
            Span::styled("╱ ", Style::new().fg(cx.p.rift)),
            Span::styled("RIFT", cx.fg().add_modifier(Modifier::BOLD)),
        ]),
        Line::styled(format!("gap {gap}"), cx.fg()),
    ];
    if area.height >= 4
        && let Some(line) = lanes::recovery_line(cx, false)
    {
        lines.push(line);
    }
    lines.push(Line::styled(action, cx.muted()));
    frame.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests;
