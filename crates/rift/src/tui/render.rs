use super::{
    app::{App, Point},
    theme::Palette,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{Axis, Block, Chart, Clear, Dataset, GraphType, Paragraph, Tabs, Wrap},
};
use rift_core::{
    bounds::{Finite, Gap},
    state::{LaneState, SolveSnapshot, TerminationReason},
};

pub fn draw(
    frame: &mut Frame<'_>,
    app: &App,
    state: &SolveSnapshot,
    points: &[Point],
    elapsed: u64,
) {
    let palette = Palette::from(app.theme);
    let area = frame.area();
    frame.render_widget(
        Block::default().style(
            Style::default()
                .bg(palette.background)
                .fg(palette.foreground),
        ),
        area,
    );
    if area.width < 32 || area.height < 8 {
        let action = if app.playback.is_some() {
            "quit"
        } else {
            "cancel"
        };
        frame.render_widget(
            Paragraph::new(format!("RIFT · Q to {action}"))
                .style(Style::default().fg(palette.foreground)),
            area,
        );
        return;
    }
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);
    header_row(frame, header, app, state, palette);
    let [logs, metrics] = if area.width >= 105 {
        Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)]).areas(body)
    } else {
        Layout::vertical([Constraint::Percentage(47), Constraint::Percentage(53)]).areas(body)
    };
    log_area(frame, logs, app, palette);
    metric_area(frame, metrics, app, state, points, elapsed, palette);
    let memory = state.resources.memory_bytes as f64 / (1_u64 << 20) as f64;
    let cpu: f64 = [
        state.resources.baseline.cpu_percent,
        state.resources.adaptive.cpu_percent,
        state.resources.observer.cpu_percent,
        state.resources.controller.cpu_percent,
    ]
    .into_iter()
    .flatten()
    .map(Finite::get)
    .sum();
    let text = if let Some(playback) = &app.playback {
        format!(" {playback}   Space pause/play  ← → events  ? help  Q quit")
    } else {
        format!(
            " {cpu:.0}% CPU  {memory:.0} MiB  {} tokens   Tab panels  T theme  ? help  Q cancel",
            state
                .statistics
                .adaptive_tokens
                .saturating_add(state.statistics.observer_tokens),
        )
    };
    frame.render_widget(
        Paragraph::new(text).style(Style::default().fg(palette.muted)),
        footer,
    );
    if app.help {
        help(frame, body, palette, app.playback.is_some());
    }
}

fn header_row(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    state: &SolveSnapshot,
    palette: Palette,
) {
    let status_color = match state.termination.as_ref().map(|t| t.reason) {
        Some(TerminationReason::Inconsistent | TerminationReason::Error) => palette.error,
        Some(TerminationReason::ResourceLimit | TerminationReason::TimeLimit) => palette.warning,
        Some(_) => palette.primal,
        None => palette.dual,
    };
    let status = state.termination.as_ref().map_or_else(
        || format!("{:?}", state.phase),
        |t| format!("{:?}", t.reason),
    );
    let header = vec![
        Line::from(vec![
            Span::styled(
                " RIFT",
                Style::default()
                    .fg(palette.foreground)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!("   {}   ", app.model)),
            Span::styled(status, Style::default().fg(status_color)),
        ]),
        Line::styled(
            format!(" {}", app.environment),
            Style::default().fg(palette.muted),
        ),
    ];
    frame.render_widget(Paragraph::new(header), area);
}

fn log_area(frame: &mut Frame<'_>, area: Rect, app: &App, palette: Palette) {
    let block = panel("Progress", palette);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [tabs, contents] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
    frame.render_widget(
        Tabs::new(app.tab_titles().iter().copied())
            .select(app.selected)
            .style(Style::default().fg(palette.muted))
            .highlight_style(
                Style::default()
                    .fg(palette.foreground)
                    .add_modifier(Modifier::BOLD),
            ),
        tabs,
    );
    let lines = app.lines(contents.height as usize);
    let text = if lines.is_empty() {
        vec![Line::styled(
            "Waiting for progress",
            Style::default().fg(palette.muted),
        )]
    } else {
        lines.into_iter().map(Line::raw).collect()
    };
    frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), contents);
}

fn metric_area(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    state: &SolveSnapshot,
    points: &[Point],
    elapsed: u64,
    palette: Palette,
) {
    let gap = match state.effective.gap {
        Gap::Unknown => "—".into(),
        Gap::Infinite => "∞".into(),
        Gap::Finite(value) => format!("{:.3}%", value.get() * 100.0),
    };
    let block = panel("Bounds", palette);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [summary, global, lanes, detail] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(inner);
    let spent = elapsed.min(app.time_limit_ms);
    let progress = vec![
        Line::styled(
            format!(
                "{} / {}   Gap {gap}",
                duration(spent),
                duration(app.time_limit_ms)
            ),
            Style::default()
                .fg(palette.foreground)
                .add_modifier(Modifier::BOLD),
        ),
        Line::styled(
            format!(
                "Primal  {}",
                value(state.effective.primal.map(|point| point.bound.value))
            ),
            Style::default().fg(palette.primal),
        ),
        Line::styled(
            format!(
                "Dual    {}",
                value(state.effective.dual.map(|point| point.value))
            ),
            Style::default().fg(palette.dual),
        ),
    ];
    frame.render_widget(Paragraph::new(progress), summary);
    plot(
        frame,
        global,
        points,
        spent,
        &[(0, "Primal", palette.primal), (1, "Dual", palette.dual)],
        palette,
    );
    plot(
        frame,
        lanes,
        points,
        spent,
        &[
            (2, "Baseline P", palette.primal),
            (3, "Baseline D", palette.dual),
            (4, "Adaptive P", palette.adaptive_primal),
            (5, "Adaptive D", palette.adaptive_dual),
        ],
        palette,
    );
    frame.render_widget(
        Paragraph::new(vec![
            lane("Baseline", &state.baseline),
            lane("Adaptive", &state.adaptive),
        ])
        .style(Style::default().fg(palette.foreground)),
        detail,
    );
}

fn panel(title: &str, palette: Palette) -> Block<'_> {
    Block::bordered()
        .title(title)
        .border_style(Style::default().fg(palette.border))
}

fn plot(
    frame: &mut Frame<'_>,
    area: Rect,
    points: &[Point],
    elapsed: u64,
    series: &[(usize, &str, Color)],
    palette: Palette,
) {
    if area.height < 4 || area.width < 16 {
        return;
    }
    let sequences: Vec<_> = series
        .iter()
        .map(|&(index, _, _)| steps(points, elapsed, index))
        .collect();
    let mut interval = [f64::INFINITY, f64::NEG_INFINITY];
    let mut datasets = Vec::new();
    for (segments, &(_, label, color)) in sequences.iter().zip(series) {
        for (i, segment) in segments.iter().enumerate() {
            for &(_, y) in segment {
                interval[0] = interval[0].min(y);
                interval[1] = interval[1].max(y);
            }
            let dataset = Dataset::default()
                .data(segment)
                .marker(Marker::Braille)
                .graph_type(GraphType::Line)
                .style(Style::default().fg(color));
            datasets.push(if i == 0 { dataset.name(label) } else { dataset });
        }
    }
    if datasets.is_empty() {
        return;
    }
    if interval[0] == interval[1] {
        let delta = (interval[0].abs() * 0.01).max(1.0);
        interval[0] = (interval[0] - delta).max(-f64::MAX);
        interval[1] = (interval[1] + delta).min(f64::MAX);
    }
    if !(interval[1] - interval[0]).is_finite() {
        return;
    }
    let axis = Style::default().fg(palette.muted);
    let x = elapsed as f64 / 1_000.0;
    let chart = Chart::new(datasets)
        .x_axis(
            Axis::default()
                .style(axis)
                .bounds([0.0, x.max(1.0)])
                .labels([Line::raw("0s"), Line::raw(format!("{x:.0}s"))]),
        )
        .y_axis(
            Axis::default()
                .style(axis)
                .bounds(interval)
                .labels(interval.map(|value| Line::raw(compact(value)))),
        );
    frame.render_widget(chart, area);
}

fn steps(points: &[Point], elapsed: u64, series: usize) -> Vec<Vec<(f64, f64)>> {
    let mut segments = Vec::new();
    let mut current = Vec::new();
    for point in points {
        let x = point.ms as f64 / 1_000.0;
        if let Some(&(_, last)) = current.last() {
            current.push((x, last));
        }
        if let Some(y) = point.values[series] {
            current.push((x, y));
        } else if !current.is_empty() {
            segments.push(std::mem::take(&mut current));
        }
    }
    if let Some(&(_, last)) = current.last() {
        current.push((elapsed as f64 / 1_000.0, last));
        segments.push(current);
    }
    segments
}

fn lane(label: &str, state: &LaneState) -> Line<'static> {
    Line::raw(format!(
        "{label:<8} {:?}  P {}  D {}",
        state.status,
        value(state.primal.map(|x| x.bound.value)),
        value(state.dual.map(|x| x.value)),
    ))
}

fn value(bound: Option<Finite>) -> String {
    bound.map_or_else(|| "—".into(), |value| compact(value.get()))
}

fn compact(value: f64) -> String {
    if value != 0.0 && !(1e-3..1e7).contains(&value.abs()) {
        format!("{value:.3e}")
    } else if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.4}").trim_end_matches('0').into()
    }
}

fn duration(milliseconds: u64) -> String {
    let seconds = milliseconds / 1_000;
    if seconds >= 3_600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3_600,
            (seconds / 60) % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

fn help(frame: &mut Frame<'_>, area: Rect, palette: Palette, replay: bool) {
    let keys = if replay {
        "Space    Pause or resume\n← →      Previous or next event\nPgUp PgDn Jump 100 events\nHome End Jump to first or last event\n+ -      Adjust playback speed\n↑ ↓      Scroll logs\nT        Switch theme\nQ Ctrl+C Close replay\n?        Close help"
    } else {
        "Tab      Switch panels\n↑ ↓      Scroll logs\nHome End Jump to start or end\nF        Toggle follow\nT        Switch theme\nQ Ctrl+C Cancel solve\n?        Close help"
    };
    let [_, row, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(keys.lines().count() as u16 + 2),
        Constraint::Fill(1),
    ])
    .areas(area);
    let [_, popup, _] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Max(48),
        Constraint::Fill(1),
    ])
    .areas(row);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(keys)
            .block(panel("Shortcuts", palette))
            .style(
                Style::default()
                    .bg(palette.background)
                    .fg(palette.foreground),
            ),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revoked_bound_draws_a_step_and_unknown_breaks_the_series() {
        let point = |ms, value| Point {
            ms,
            values: [value, None, None, None, None, None],
        };
        let segments = steps(
            &[
                point(0, Some(8.0)),
                point(1_000, Some(10.0)),
                point(2_000, Some(7.0)),
                point(3_000, None),
                point(4_000, Some(9.0)),
            ],
            5_000,
            0,
        );
        assert_eq!(
            segments,
            [
                vec![
                    (0.0, 8.0),
                    (1.0, 8.0),
                    (1.0, 10.0),
                    (2.0, 10.0),
                    (2.0, 7.0),
                    (3.0, 7.0)
                ],
                vec![(4.0, 9.0), (5.0, 9.0)],
            ]
        );
    }

    #[test]
    fn compact_and_wide_layouts_render_in_dark_and_light_themes() -> anyhow::Result<()> {
        use crate::{
            config::{Settings, Theme},
            session::SessionPaths,
        };
        use clap::Parser;
        use ratatui::{Terminal, backend::TestBackend};
        use rift_core::{
            ModelId, SessionId, claim::TrustPolicy, controller::Controller, model::ObjectiveSense,
            state::ControllerConfig, verifier::Tolerances,
        };
        let args = crate::cli::Cli::try_parse_from(["rift", "fixture.mps"])?;
        let config = Settings::default().resolve(args.solve)?;
        let temp = tempfile::tempdir()?;
        let id = SessionId(uuid::Uuid::new_v4());
        let paths = SessionPaths::create(temp.path(), id)?;
        let mut app = App::new(&paths, &config);
        let controller = Controller::new(
            id,
            ControllerConfig {
                model_id: ModelId::of(b"fixture"),
                objective_sense: ObjectiveSense::Minimize,
                trust_policy: TrustPolicy::default(),
                relative_gap_limit: Finite::ZERO,
                time_limit_ms: 10_000,
                tolerances: Tolerances::default(),
            },
        )?;
        for (width, height, theme) in [(143, 38, Theme::Dark), (76, 31, Theme::Light)] {
            app.theme = theme;
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            terminal.draw(|frame| draw(frame, &app, controller.snapshot(), &[], 0))?;
            let buffer = terminal.backend().buffer();
            let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            for label in [
                "RIFT",
                "fixture.mps",
                "Observer",
                "Primal",
                "Baseline",
                "Adaptive",
            ] {
                assert!(text.contains(label), "{width}x{height}: {label}");
            }
            assert_eq!(buffer[(0, 0)].bg, Palette::from(theme).background);
        }
        Ok(())
    }
}
