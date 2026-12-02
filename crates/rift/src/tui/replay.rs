use super::{
    Screen,
    app::{App, HISTORY_POINTS, Info, Playback, Point},
    render,
    text::Lang,
    theme::Mode,
};
use crate::{config::Settings, journal};
use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use rift_core::state::SolveSnapshot;
use std::{
    borrow::Cow,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Timeline {
    events: Vec<Recorded>,
    points: Vec<Point>,
    lines: Vec<String>,
}

struct Recorded {
    state: SolveSnapshot,
    points: usize,
}

impl Timeline {
    fn record(&mut self, snapshot: &SolveSnapshot, line: &str) {
        let point = Point::from(snapshot);
        if self
            .points
            .last()
            .is_none_or(|last| last.values != point.values)
        {
            self.points.push(point);
        }
        self.lines.push(line.to_owned());
        self.events.push(Recorded {
            state: snapshot.clone(),
            points: self.points.len(),
        });
    }

    fn at_time(&self, elapsed_ms: u64) -> usize {
        self.events
            .partition_point(|event| event.state.elapsed_ms <= elapsed_ms)
            .saturating_sub(1)
    }

    fn search(&self, id: u64) -> Result<usize> {
        self.events
            .binary_search_by_key(&id, |event| event.state.last_event.0)
            .ok()
            .with_context(|| format!("journal has no event #{id}"))
    }
}

pub fn run(root: &Path, mut speed: f64, from_event: Option<u64>) -> Result<()> {
    let mut timeline = Timeline::default();
    let replayed = journal::replay(root, |state, line| timeline.record(state, line))?;
    let manifest = replayed.manifest;
    let settings: Settings = toml::from_str(&std::fs::read_to_string(root.join("config.toml"))?)?;
    let lang = Lang::from_setting(&settings.ui.language);
    let info = Info {
        model: manifest
            .model_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("session {}", &manifest.session_id.to_string()[..8])),
        baseline: format!("{} {}", manifest.baseline.name, manifest.baseline.version),
        agent: manifest.adaptive.as_ref().and_then(|a| a.model.clone()),
        observer: manifest.observer.is_some(),
        time_limit_ms: manifest.controller.time_limit_ms,
        gap_limit: manifest.controller.relative_gap_limit.get(),
        threads: Some(manifest.resources.threads),
    };
    let mode = Mode::resolve(settings.ui.theme);
    let mut view = App::replay(info, lang, mode, root);
    // Each journal line yields zero or more timeline entries; remember the count after each.
    let mut reached = Vec::with_capacity(timeline.lines.len());
    for line in &timeline.lines {
        view.feeds.timeline.push_line(line.as_bytes());
        reached.push(view.feeds.timeline.entries.len());
    }
    let last = timeline.events.len() - 1;
    let mut index = from_event
        .map(|id| timeline.search(id))
        .transpose()?
        .unwrap_or(0);
    let mut playhead_ms = timeline.events[index].state.elapsed_ms as f64;
    let mut playing = from_event.is_none();
    let mut screen = Screen::enter()?;
    let refresh = Duration::from_millis(100);
    let mut tick = Instant::now();
    loop {
        let draw_at = Instant::now();
        if playing {
            playhead_ms += draw_at.duration_since(tick).as_secs_f64() * 1000.0 * speed;
            index = timeline.at_time(playhead_ms as u64);
            if index == last {
                playing = false;
                playhead_ms = timeline.events[last].state.elapsed_ms as f64;
            }
        }
        tick = draw_at;
        let entry = &timeline.events[index];
        view.feeds.visible = Some(reached[index]);
        view.playback = Some(Playback {
            playing,
            speed,
            position: index,
            total: last + 1,
            event: entry.state.last_event.0,
            last_event: timeline.events[last].state.last_event.0,
        });
        let points = visible_points(&timeline.points[..entry.points]);
        let shown = (playhead_ms as u64).max(entry.state.elapsed_ms);
        screen
            .terminal
            .draw(|frame| render::draw(frame, &view, &entry.state, &points, shown))?;

        let timeout = refresh.saturating_sub(draw_at.elapsed());
        if event::poll(timeout)?
            && let Event::Key(key) = event::read()?
            && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
        {
            let seek = match key.code {
                KeyCode::Char(' ') => {
                    playing = !playing && index < last;
                    tick = Instant::now();
                    None
                }
                KeyCode::Char('+' | '=') => {
                    speed = (speed * 2.0).min(64.0);
                    None
                }
                KeyCode::Char('-') => {
                    speed = (speed / 2.0).max(0.25);
                    None
                }
                KeyCode::Left => Some(index.saturating_sub(1)),
                KeyCode::Right => Some((index + 1).min(last)),
                KeyCode::PageUp => Some(index.saturating_sub(100)),
                KeyCode::PageDown => Some((index + 100).min(last)),
                KeyCode::Home => Some(0),
                KeyCode::End => Some(last),
                _ => {
                    if view.key(key) {
                        return Ok(());
                    }
                    None
                }
            };
            if let Some(target) = seek {
                index = target;
                playing = false;
                playhead_ms = timeline.events[index].state.elapsed_ms as f64;
                view.follow = true;
            }
        }
    }
}

fn visible_points(points: &[Point]) -> Cow<'_, [Point]> {
    if points.len() <= HISTORY_POINTS {
        return Cow::Borrowed(points);
    }
    let (older, recent) = points.split_at(points.len() - HISTORY_POINTS / 2);
    let step = older.len().div_ceil(HISTORY_POINTS / 2);
    Cow::Owned(older.iter().step_by(step).chain(recent).copied().collect())
}
