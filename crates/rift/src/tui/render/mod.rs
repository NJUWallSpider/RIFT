//! Drawing. The screen is organised around the rift between the native solver lane
//! (the old paradigm) and the agent lane (the new one).

mod chart;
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
    let splash = state.phase == SessionPhase::Preparing
        && app.playback.is_none()
        && app.view == View::Overview;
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
    let wide = area.width >= 120;
    let medium = area.width >= 80;
    let gauge_height = if area.height >= 26 { 5 } else { 4 };
    let lane_height = if medium { 6 } else { 2 };
    let [gauge, _, lanes_area, _, rest] = Layout::vertical([
        Constraint::Length(gauge_height),
        Constraint::Length(1),
        Constraint::Length(lane_height),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);
    rift::draw(frame, gauge, cx);
    rule(frame, area_row(area, gauge.bottom()), cx);
    if medium {
        lanes::cards(frame, lanes_area, cx);
    } else {
        lanes::compact(frame, lanes_area, cx);
    }
    rule(frame, area_row(area, lanes_area.bottom()), cx);
    // The lower band is split between the observer's narrative and the record
    // (chart + timeline). The observer gets the larger share: it explains what
    // the numbers above cannot.
    let observer = cx.app.info.observer;
    if wide {
        let [left, _, right] = Layout::horizontal([
            Constraint::Percentage(55),
            Constraint::Length(2),
            Constraint::Fill(1),
        ])
        .areas(rest);
        if observer {
            streams::observer_panel(frame, left, cx);
        } else {
            chart::draw(frame, left, cx);
        }
        let chart_height = if observer && right.height >= 20 {
            right.height * 2 / 5
        } else {
            0
        };
        let [chart_area, timeline] =
            Layout::vertical([Constraint::Length(chart_height), Constraint::Fill(1)]).areas(right);
        if chart_height > 0 {
            chart::draw(frame, chart_area, cx);
        }
        streams::timeline(frame, timeline, cx, false);
    } else if observer {
        let [panel, timeline] =
            Layout::vertical([Constraint::Percentage(60), Constraint::Fill(1)]).areas(rest);
        streams::observer_panel(frame, panel, cx);
        streams::timeline(frame, timeline, cx, false);
    } else if medium && rest.height >= 14 {
        let [chart_area, timeline] =
            Layout::vertical([Constraint::Percentage(50), Constraint::Fill(1)]).areas(rest);
        chart::draw(frame, chart_area, cx);
        streams::timeline(frame, timeline, cx, false);
    } else {
        streams::timeline(frame, rest, cx, false);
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

/// Playback position along the whole journal, with accepted solutions marked.
fn scrubber(cx: &Ctx<'_>, width: usize) -> Line<'static> {
    let Some(playback) = &cx.app.playback else {
        return Line::default();
    };
    let width = width.max(4);
    let total = cx.app.feeds.timeline.entries.len().max(1);
    let head = playback.position * width / playback.total.max(1);
    let mut marks = vec![false; width];
    for (index, entry) in cx.app.feeds.timeline.entries.iter().enumerate() {
        if entry.mark == super::feed::Mark::Accepted {
            marks[(index * width / total).min(width - 1)] = true;
        }
    }
    let spans = (0..width)
        .map(|i| {
            if i == head.min(width - 1) {
                Span::styled("●", Style::new().fg(cx.p.rift))
            } else if marks[i] {
                Span::styled(
                    "◆",
                    Style::new().fg(if i < head { cx.p.ok } else { cx.p.faint }),
                )
            } else if i < head {
                Span::styled("━", Style::new().fg(cx.p.rift))
            } else {
                Span::styled("─", Style::new().fg(cx.p.hairline))
            }
        })
        .collect::<Vec<_>>();
    Line::from(spans)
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
    let mut tabs = Line::from(spans);
    if cx.app.playback.is_some() && area.width >= 100 {
        // Replays trade the view names for the scrubber; the number keys still work.
        let numbers: Vec<Span> = (1..=View::ALL.len())
            .map(|n| {
                let active = View::ALL[n - 1] == cx.app.view;
                Span::styled(
                    format!("{n}"),
                    if active {
                        Style::new().fg(cx.p.background).bg(cx.p.rift)
                    } else {
                        cx.faint()
                    },
                )
            })
            .collect();
        let mut row = vec![Span::raw(" ")];
        for number in numbers {
            row.push(number);
            row.push(Span::raw(" "));
        }
        row.push(Span::raw(" "));
        let width = (area.width as usize).saturating_sub(row.len() + 58);
        row.extend(scrubber(cx, width).spans);
        tabs = Line::from(row);
    }
    let used = tabs.width() as u16;
    frame.render_widget(Paragraph::new(tabs), area);
    let keys = match &cx.app.playback {
        Some(_) => cx.t(
            "Space play  ←→ step  +− speed  T theme  ? help  Q quit ",
            "空格 播放  ←→ 单步  +− 速度  T 主题  ? 帮助  Q 退出 ",
        ),
        None if cx.state.phase == SessionPhase::Finished => cx.t(
            "Results saved  ·  ↑↓ scroll  T theme  ? help  Q quit ",
            "结果已保存  ·  ↑↓ 滚动  T 主题  ? 帮助  Q 退出 ",
        ),
        None => cx.t(
            "↑↓ scroll  T theme  ? help  Q cancel ",
            "↑↓ 滚动  T 主题  ? 帮助  Q 取消 ",
        ),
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
    let action = if cx.app.playback.is_some() {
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
