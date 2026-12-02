use super::{
    feed::{Entry, RawLog, Reports, Tail, Timeline, Transcript},
    text::Lang,
    theme::Mode,
};
use crate::{config::SolveConfig, session::SessionPaths};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rift_core::state::SolveSnapshot;
use std::{collections::VecDeque, path::Path, sync::Mutex};

pub const HISTORY_POINTS: usize = 4096;

/// Series indices into `Point::values`.
pub const PRIMAL: usize = 0;
pub const DUAL: usize = 1;
pub const BASELINE_PRIMAL: usize = 2;
pub const BASELINE_DUAL: usize = 3;
pub const ADAPTIVE_PRIMAL: usize = 4;
pub const ADAPTIVE_DUAL: usize = 5;
pub const GAP: usize = 6;

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub ms: u64,
    pub values: [Option<f64>; 7],
}

impl From<&SolveSnapshot> for Point {
    fn from(snapshot: &SolveSnapshot) -> Self {
        Self {
            ms: snapshot.elapsed_ms,
            values: [
                snapshot.effective.primal.map(|x| x.bound.value.get()),
                snapshot.effective.dual.map(|x| x.value.get()),
                snapshot.baseline.primal.map(|x| x.bound.value.get()),
                snapshot.baseline.dual.map(|x| x.value.get()),
                snapshot.adaptive.primal.map(|x| x.bound.value.get()),
                snapshot.adaptive.dual.map(|x| x.value.get()),
                snapshot.effective.gap.finite().map(|x| x.get()),
            ],
        }
    }
}

#[derive(Default)]
pub struct History(Mutex<VecDeque<Point>>);

impl History {
    pub fn record(&self, snapshot: &SolveSnapshot) {
        let point = Point::from(snapshot);
        let mut points = self.0.lock().expect("UI history");
        if points
            .back()
            .is_some_and(|last| last.values == point.values)
        {
            return;
        }
        if points.len() == HISTORY_POINTS {
            // Older display samples are reduced; the event journal retains every transition.
            let keep: Vec<_> = points
                .drain(..HISTORY_POINTS / 2)
                .enumerate()
                .filter_map(|(index, point)| (index % 2 == 0).then_some(point))
                .collect();
            for point in keep.into_iter().rev() {
                points.push_front(point);
            }
        }
        points.push_back(point);
    }

    pub fn points(&self) -> Vec<Point> {
        self.0.lock().expect("UI history").iter().copied().collect()
    }
}

/// Last time a series changed value, used for "last improvement" readouts.
pub fn last_change(points: &[Point], series: usize) -> Option<u64> {
    let mut previous = None;
    let mut changed = None;
    for point in points {
        let value = point.values[series];
        if value.is_some() && value != previous {
            changed = Some(point.ms);
        }
        previous = value;
    }
    changed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Overview,
    Adaptive,
    Baseline,
    Observer,
    Timeline,
}

impl View {
    pub const ALL: [Self; 5] = [
        Self::Overview,
        Self::Adaptive,
        Self::Baseline,
        Self::Observer,
        Self::Timeline,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&v| v == self).unwrap_or(0)
    }
}

/// Static facts about the run shown in the header.
pub struct Info {
    pub model: String,
    pub baseline: String,
    pub agent: Option<String>,
    pub observer: bool,
    pub time_limit_ms: u64,
    pub gap_limit: f64,
    pub threads: Option<u32>,
}

pub struct Feeds {
    pub timeline: Timeline,
    pub transcript: Transcript,
    pub reports: Reports,
    pub baseline: RawLog,
    /// During replay, how many timeline entries the playhead has reached.
    pub visible: Option<usize>,
    tails: Option<[Tail; 4]>,
}

impl Feeds {
    fn new(lang: Lang, root: Option<&Path>, paths: Option<&SessionPaths>) -> Self {
        let tails = paths.map(|paths| {
            [
                Tail::new(paths.root.join("events.jsonl")),
                Tail::new(paths.adaptive.join("transcript.jsonl")),
                Tail::new(paths.observer.join("reports.jsonl")),
                Tail::new(paths.input.join("baseline.log")),
            ]
        });
        let mut feeds = Self {
            timeline: if root.is_some() {
                Timeline::complete(lang == Lang::Zh)
            } else {
                Timeline::new(lang == Lang::Zh)
            },
            visible: None,
            transcript: Transcript::default(),
            reports: Reports::default(),
            baseline: RawLog::default(),
            tails,
        };
        if let Some(root) = root {
            // Replay shows the agent and solver logs in full; the timeline follows the playhead.
            let mut transcript = Tail::new(root.join("adaptive").join("transcript.jsonl"));
            let mut baseline = Tail::new(root.join("input").join("baseline.log"));
            let _ = transcript.poll(|line| feeds.transcript.push_line(line));
            let _ = baseline.poll(|line| feeds.baseline.push_line(line));
            feeds.transcript.turn_running = false;
            for item in &mut feeds.transcript.items {
                item.running = false;
            }
        }
        feeds
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        let count = self.visible.unwrap_or(self.timeline.entries.len());
        self.timeline.entries.iter().take(count)
    }

    pub fn poll(&mut self) -> Result<bool> {
        let Some([events, transcript, reports, baseline]) = &mut self.tails else {
            return Ok(false);
        };
        let mut changed = events.poll(|line| self.timeline.push_line(line))?;
        changed |= transcript.poll(|line| self.transcript.push_line(line))?;
        changed |= reports.poll(|line| self.reports.push_line(line))?;
        changed |= baseline.poll(|line| self.baseline.push_line(line))?;
        Ok(changed)
    }
}

pub struct Playback {
    pub playing: bool,
    pub speed: f64,
    pub position: usize,
    pub total: usize,
    pub event: u64,
    pub last_event: u64,
}

pub struct App {
    pub info: Info,
    pub lang: Lang,
    pub mode: Mode,
    pub view: View,
    pub scroll: usize,
    pub follow: bool,
    pub help: bool,
    pub playback: Option<Playback>,
    pub feeds: Feeds,
}

impl App {
    pub fn new(paths: &SessionPaths, config: &SolveConfig, mode: Mode) -> Self {
        let lang = Lang::from_setting(&config.settings.ui.language);
        let model = config
            .mps
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let agent = config.settings.adaptive.model.clone();
        Self::build(
            Info {
                model,
                baseline: config.settings.solver.backend.name().into(),
                agent,
                observer: config.settings.observer.enabled,
                time_limit_ms: config.budget.time_limit.as_millis() as u64,
                gap_limit: config.gap_limit.get(),
                threads: Some(config.budget.threads),
            },
            lang,
            mode,
            Feeds::new(lang, None, Some(paths)),
        )
    }

    pub fn replay(info: Info, lang: Lang, mode: Mode, root: &Path) -> Self {
        let feeds = Feeds::new(lang, Some(root), None);
        Self::build(info, lang, mode, feeds)
    }

    fn build(info: Info, lang: Lang, mode: Mode, feeds: Feeds) -> Self {
        Self {
            info,
            lang,
            mode,
            view: View::Overview,
            scroll: 0,
            follow: true,
            help: false,
            playback: None,
            feeds,
        }
    }

    pub fn poll(&mut self) -> Result<bool> {
        self.feeds.poll()
    }

    fn select(&mut self, view: View) {
        if self.view != view {
            self.view = view;
            self.follow = true;
            self.scroll = 0;
        }
    }

    /// Handles a key and returns whether the user asked to quit.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Tab => self.select(View::ALL[(self.view.index() + 1) % View::ALL.len()]),
            KeyCode::BackTab => {
                self.select(View::ALL[(self.view.index() + View::ALL.len() - 1) % View::ALL.len()])
            }
            KeyCode::Char(c @ '1'..='5') => self.select(View::ALL[c as usize - '1' as usize]),
            KeyCode::Esc if self.help => self.help = false,
            KeyCode::Esc => self.select(View::Overview),
            KeyCode::Up | KeyCode::Char('k') => self.scroll_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_by(1),
            KeyCode::PageUp if self.playback.is_none() => self.scroll_by(-15),
            KeyCode::PageDown if self.playback.is_none() => self.scroll_by(15),
            KeyCode::Home if self.playback.is_none() => {
                self.follow = false;
                self.scroll = 0;
            }
            KeyCode::End if self.playback.is_none() => self.follow = true,
            KeyCode::Char('f' | 'F') => self.follow = !self.follow,
            KeyCode::Char('t' | 'T') => self.mode = self.mode.toggled(),
            KeyCode::Char('?') => self.help = !self.help,
            KeyCode::Char('q' | 'Q') => return true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,
            _ => {}
        }
        false
    }

    /// Scroll offsets count rows up from the bottom, so following is offset zero.
    fn scroll_by(&mut self, delta: isize) {
        if self.follow {
            self.follow = false;
            self.scroll = 0;
        }
        self.scroll = self.scroll.saturating_add_signed(-delta);
        if self.scroll == 0 && delta > 0 {
            self.follow = true;
        }
    }
}
