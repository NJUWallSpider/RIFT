use super::{
    feed::{Entry, RawLog, Reports, Tail, Timeline, Transcript},
    text::Lang,
    theme::Mode,
};
use crate::{config::SolveConfig, session::SessionPaths};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rift_core::{
    bounds::{Bound, Gap, relative_gap},
    claim::TrustLevel,
    event::Lane,
    state::{EffectiveBounds, SolveSnapshot},
};

use std::{collections::VecDeque, sync::Mutex};

/// The controller also tracks provisional claims to decide when to issue a proof goal.
/// Plot only bounds eligible to stop the run. Preserve its exact certified gap on acceptance.
pub fn display_bounds(state: &SolveSnapshot) -> EffectiveBounds {
    let mut bounds = state.effective;
    if !state.no_verify
        && bounds
            .dual
            .is_some_and(|d| d.trust == TrustLevel::AgentReported)
    {
        bounds.dual = state
            .baseline
            .dual
            .filter(|d| d.trust == TrustLevel::SolverReported);
        let normalize = |v: Option<rift_core::bounds::Finite>| -> Bound {
            v.and_then(|x| state.objective_sense.normalize(x.get()).try_into().ok())
                .into()
        };
        if bounds.gap != Gap::Unknown {
            bounds.gap = relative_gap(
                normalize(bounds.primal.map(|p| p.bound.value)),
                normalize(bounds.dual.map(|d| d.value)),
            );
        }
        bounds.corrected_dual = false;
    }
    bounds
}

const HISTORY_POINTS: usize = 4096;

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
    sources: [Option<(Lane, TrustLevel)>; 2],
    gap: Gap,
}

impl From<&SolveSnapshot> for Point {
    fn from(snapshot: &SolveSnapshot) -> Self {
        let bounds = display_bounds(snapshot);
        Self {
            ms: snapshot.elapsed_ms,
            sources: [bounds.primal.map(|p| p.bound), bounds.dual]
                .map(|b| b.map(|v| (v.source, v.trust))),
            gap: bounds.gap,
            values: [
                bounds.primal.map(|x| x.bound.value.get()),
                bounds.dual.map(|x| x.value.get()),
                snapshot.baseline.primal.map(|x| x.bound.value.get()),
                snapshot.baseline.dual.map(|x| x.value.get()),
                snapshot.adaptive.primal.map(|x| x.bound.value.get()),
                snapshot.adaptive.dual.map(|x| x.value.get()),
                bounds.gap.finite().map(|x| x.get()),
            ],
        }
    }
}

#[derive(Debug, Default)]
pub struct History {
    points: Mutex<VecDeque<Point>>,
    nodes: Mutex<Option<u64>>,
}

impl History {
    pub fn record_nodes(&self, nodes: u64) {
        *self.nodes.lock().expect("worker progress") = Some(nodes);
    }

    pub fn nodes(&self) -> Option<u64> {
        *self.nodes.lock().expect("worker progress")
    }
    pub fn record(&self, snapshot: &SolveSnapshot) {
        let point = Point::from(snapshot);
        let mut points = self.points.lock().expect("UI history");
        if points.back().is_some_and(|last| {
            last.values == point.values && last.sources == point.sources && last.gap == point.gap
        }) {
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
        self.points
            .lock()
            .expect("UI history")
            .iter()
            .copied()
            .collect()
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
    Observer,
    Baseline,
    Timeline,
    Proof,
}

impl View {
    pub const ALL: [Self; 5] = [
        Self::Overview,
        Self::Observer,
        Self::Baseline,
        Self::Timeline,
        Self::Proof,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&v| v == self).unwrap_or(0)
    }
}

/// Static facts about the run shown in the header.
pub struct Info {
    pub model: String,
    pub baseline: String,
    pub agent: String,
    pub observer: bool,
    pub time_limit_ms: u64,
    pub gap_limit: f64,
    pub baseline_threads: u32,
    pub adaptive_threads: u32,
    pub memory_mib: Option<u32>,
}

pub struct Feeds {
    pub timeline: Timeline,
    pub transcript: Transcript,
    pub reports: Reports,
    pub baseline: RawLog,
    tails: Option<[Tail; 4]>,
}

impl Feeds {
    pub fn new(lang: Lang, paths: Option<&SessionPaths>) -> Self {
        Self {
            timeline: Timeline::new(lang == Lang::Zh),
            transcript: Transcript::default(),
            reports: Reports::default(),
            baseline: RawLog::default(),
            tails: paths.map(|paths| {
                [
                    Tail::new(paths.root.join("events.jsonl")),
                    Tail::new(paths.adaptive.join("transcript.jsonl")),
                    Tail::new(paths.observer.join("reports.jsonl")),
                    Tail::new(paths.input.join("baseline.log")),
                ]
            }),
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.timeline.entries.iter()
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

pub struct App {
    pub info: Info,
    pub lang: Lang,
    pub mode: Mode,
    pub view: View,
    /// First visible row when follow is disabled. The renderer measures wrapped rows.
    pub scroll: usize,
    pub scroll_end: std::cell::Cell<usize>,
    pub page_size: std::cell::Cell<usize>,
    pub follow: bool,
    pub help: bool,
    pub feeds: Feeds,
    pub nodes: Option<String>,
    pub replay: Option<super::demo::Playback>,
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
        Self {
            info: Info {
                model,
                baseline: config.settings.solver.backend.name().into(),
                agent: config.settings.adaptive.model.clone(),
                observer: config.settings.observer.enabled,
                time_limit_ms: config.budget.time_limit.as_millis() as u64,
                gap_limit: config.gap_limit.get(),
                baseline_threads: config.budget.baseline_threads,
                adaptive_threads: config.budget.adaptive_threads,
                memory_mib: config.budget.memory_limit_mib.map(|v| v.get()),
            },
            lang,
            mode,
            view: View::Overview,
            scroll: 0,
            scroll_end: Default::default(),
            page_size: Default::default(),
            follow: true,
            help: false,
            feeds: Feeds::new(lang, Some(paths)),
            nodes: None,
            replay: None,
        }
    }

    pub fn poll(&mut self) -> Result<bool> {
        self.feeds.poll()
    }

    fn select(&mut self, view: View) {
        if self.view != view {
            self.view = view;
            self.scroll_end.set(0);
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
            KeyCode::PageUp => self.scroll_by(-(self.page_size.get() as isize)),
            KeyCode::PageDown => self.scroll_by(self.page_size.get() as isize),
            KeyCode::Home => {
                self.follow = false;
                self.scroll = 0;
            }
            KeyCode::End => self.follow = true,
            KeyCode::Char('f' | 'F') => {
                self.scroll = self.scroll_end.get();
                self.follow = !self.follow;
            }
            KeyCode::Char('t' | 'T') => self.mode = self.mode.toggled(),
            KeyCode::Char('?') => self.help = !self.help,
            KeyCode::Char('q' | 'Q') => return true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,
            _ => {}
        }
        false
    }

    fn scroll_by(&mut self, delta: isize) {
        let end = self.scroll_end.get();
        let start = if self.follow {
            end
        } else {
            self.scroll.min(end)
        };
        self.scroll = start.saturating_add_signed(delta).min(end);
        self.follow = self.scroll == end;
    }
}
