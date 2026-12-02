use super::{
    super::app::{ADAPTIVE_PRIMAL, BASELINE_PRIMAL, DUAL, GAP, PRIMAL, Point},
    Ctx, format,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{Axis, Chart, Dataset, GraphType},
};

pub fn draw(frame: &mut Frame<'_>, area: Rect, cx: &Ctx<'_>) {
    if area.height < 5 || area.width < 24 {
        return;
    }
    let p = cx.p;
    let legend = Line::from(vec![
        Span::styled("━ ", Style::new().fg(p.old)),
        Span::styled(
            cx.t("incumbent from baseline  ", "基线提供的最优解  "),
            cx.muted(),
        ),
        Span::styled("━ ", Style::new().fg(p.rift)),
        Span::styled(cx.t("from adaptive  ", "自适应提供  "), cx.muted()),
        Span::styled("━ ", Style::new().fg(p.dual)),
        Span::styled(cx.t("dual bound", "对偶界"), cx.muted()),
    ]);
    super::section(frame, area, cx, cx.t("Convergence", "收敛"), legend);
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    let gap_height = if body.height >= 14 { 6 } else { 0 };
    let [bounds, gap] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(gap_height)]).areas(body);
    let spent = cx.spent();
    // The incumbent is drawn in the colour of the lane that holds it at each moment.
    let holder = holders(cx);
    let baseline = steps(cx.points, spent, PRIMAL, Some);
    let mut series: Vec<(Vec<(f64, f64)>, Color)> = Vec::new();
    for segment in baseline {
        for piece in split_by_holder(&segment, &holder) {
            let color = if piece.1 { p.rift } else { p.old };
            series.push((piece.0, color));
        }
    }
    for segment in steps(cx.points, spent, DUAL, Some) {
        series.push((segment, p.dual));
    }
    let lines: Vec<_> = series
        .iter()
        .map(|(data, color)| (data.as_slice(), *color, Marker::Braille, GraphType::Line))
        .collect();
    plot(frame, bounds, cx, &lines, spent, false);
    if gap_height > 0 {
        let gaps = steps(cx.points, spent, GAP, |v| (v > 0.0).then(|| v.log10()));
        let series: Vec<_> = gaps
            .iter()
            .map(|s| (s.as_slice(), p.rift, Marker::Braille, GraphType::Line))
            .collect();
        plot(frame, gap, cx, &series, spent, true);
    }
}

/// Times (seconds) at which the adaptive lane took or lost the incumbent.
fn holders(cx: &Ctx<'_>) -> Vec<(f64, bool)> {
    let mut changes = Vec::new();
    let mut last = None;
    for point in cx.points {
        let adaptive = point.values[PRIMAL].is_some()
            && point.values[PRIMAL] == point.values[ADAPTIVE_PRIMAL]
            && point.values[PRIMAL] != point.values[BASELINE_PRIMAL];
        if last != Some(adaptive) {
            changes.push((point.ms as f64 / 1_000.0, adaptive));
            last = Some(adaptive);
        }
    }
    changes
}

fn split_by_holder(segment: &[(f64, f64)], holder: &[(f64, bool)]) -> Vec<(Vec<(f64, f64)>, bool)> {
    let at = |x: f64| {
        holder
            .iter()
            .rev()
            .find(|(t, _)| *t <= x)
            .is_some_and(|(_, adaptive)| *adaptive)
    };
    let mut pieces: Vec<(Vec<(f64, f64)>, bool)> = Vec::new();
    for window in segment.windows(2) {
        let (a, b) = (window[0], window[1]);
        let owner = at(a.0);
        match pieces.last_mut() {
            Some((data, current)) if *current == owner => data.push(b),
            _ => pieces.push((vec![a, b], owner)),
        }
    }
    if segment.len() == 1 {
        pieces.push((segment.to_vec(), at(segment[0].0)));
    }
    pieces
}

/// Data points, colour, marker and line type for one plotted series.
type Series<'a> = (&'a [(f64, f64)], Color, Marker, GraphType);

/// Both charts share one label width so their plot areas line up.
const LABEL: usize = 9;

fn pad(text: String) -> Line<'static> {
    Line::raw(format!("{text:>LABEL$}"))
}

fn plot(
    frame: &mut Frame<'_>,
    area: Rect,
    cx: &Ctx<'_>,
    series: &[Series<'_>],
    spent: u64,
    log_gap: bool,
) {
    let mut interval = [f64::INFINITY, f64::NEG_INFINITY];
    for (data, ..) in series {
        for &(_, y) in *data {
            interval[0] = interval[0].min(y);
            interval[1] = interval[1].max(y);
        }
    }
    let target = cx.app.info.gap_limit.max(1e-9).log10();
    if log_gap && interval[0].is_finite() {
        interval[0] = interval[0].min(target);
        interval[1] = interval[1].max(target);
    }
    if !interval[0].is_finite() {
        if !log_gap {
            frame.render_widget(
                ratatui::widgets::Paragraph::new(
                    Line::styled(
                        cx.t("Waiting for the first bound…", "等待第一个界…"),
                        cx.faint(),
                    )
                    .centered(),
                ),
                Rect::new(area.x, area.y + area.height / 2, area.width, 1),
            );
        }
        return;
    }
    if interval[0] == interval[1] {
        let delta = (interval[0].abs() * 0.01).max(if log_gap { 0.5 } else { 1.0 });
        interval = [interval[0] - delta, interval[1] + delta];
    } else {
        let pad = (interval[1] - interval[0]) * 0.06;
        interval = [interval[0] - pad, interval[1] + pad];
    }
    if !(interval[1] - interval[0]).is_finite() {
        return;
    }
    let x = (spent as f64 / 1_000.0).max(1.0);
    let target_line = [(0.0, target), (x, target)];
    let mut datasets: Vec<Dataset> = Vec::new();
    if log_gap {
        datasets.push(
            Dataset::default()
                .data(&target_line)
                .marker(Marker::Dot)
                .graph_type(GraphType::Line)
                .style(Style::new().fg(cx.p.ok)),
        );
    }
    for (data, color, marker, kind) in series {
        datasets.push(
            Dataset::default()
                .data(data)
                .marker(*marker)
                .graph_type(*kind)
                .style(Style::new().fg(*color)),
        );
    }
    let axis = Style::new().fg(cx.p.faint);
    let labels = if log_gap {
        vec![
            pad(format::percent(10f64.powf(interval[0]))),
            pad(cx.t("log gap", "对数差距").into()),
            pad(format::percent(10f64.powf(interval[1]))),
        ]
    } else {
        interval.map(|value| pad(format::compact(value))).to_vec()
    };
    let chart = Chart::new(datasets)
        .style(Style::new().fg(cx.p.muted))
        .legend_position(None)
        .x_axis(
            Axis::default()
                .style(axis)
                .bounds([0.0, x])
                .labels(if log_gap {
                    vec![
                        Line::raw("00:00"),
                        Line::raw(format::clock(spent / 2)),
                        Line::raw(format::clock(spent)),
                    ]
                } else {
                    vec![]
                }),
        )
        .y_axis(Axis::default().style(axis).bounds(interval).labels(labels));
    frame.render_widget(chart, area);
}

/// Step lines for one series; a missing value breaks the series.
pub fn steps(
    points: &[Point],
    elapsed: u64,
    series: usize,
    map: impl Fn(f64) -> Option<f64>,
) -> Vec<Vec<(f64, f64)>> {
    let mut segments = Vec::new();
    let mut current = Vec::new();
    for point in points.iter().filter(|point| point.ms <= elapsed) {
        let x = point.ms as f64 / 1_000.0;
        if let Some(&(_, last)) = current.last() {
            current.push((x, last));
        }
        if let Some(y) = point.values[series].and_then(&map) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revoked_bound_draws_a_step_and_unknown_breaks_the_series() {
        let point = |ms, value| Point {
            ms,
            values: [value, None, None, None, None, None, None],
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
            Some,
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
}
