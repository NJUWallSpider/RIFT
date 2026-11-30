use crate::{
    config::{SolveConfig, Theme},
    session::SessionPaths,
};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rift_core::state::SolveSnapshot;
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
    sync::Mutex,
};

const HISTORY_POINTS: usize = 4096;
const LOG_LINES: usize = 900;
const MAX_READ: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub ms: u64,
    pub values: [Option<f64>; 6],
}

#[derive(Default)]
pub struct History(Mutex<VecDeque<Point>>);

impl History {
    pub fn record(&self, snapshot: &SolveSnapshot) {
        let point = Point {
            ms: snapshot.elapsed_ms,
            values: [
                snapshot.effective.primal.map(|x| x.bound.value.get()),
                snapshot.effective.dual.map(|x| x.value.get()),
                snapshot.baseline.primal.map(|x| x.bound.value.get()),
                snapshot.baseline.dual.map(|x| x.value.get()),
                snapshot.adaptive.primal.map(|x| x.bound.value.get()),
                snapshot.adaptive.dual.map(|x| x.value.get()),
            ],
        };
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

pub struct App {
    pub model: String,
    pub environment: String,
    pub time_limit_ms: u64,
    pub theme: Theme,
    pub selected: usize,
    pub scroll: usize,
    pub follow: bool,
    pub help: bool,
    panels: [Tail; 4],
}

pub const TITLES: [&str; 4] = ["Observer", "Adaptive", "Baseline", "Events"];

impl App {
    pub fn new(paths: &SessionPaths, config: &SolveConfig) -> Self {
        let model = config
            .mps
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let environment = format!(
            "{} · {:?} network · {}",
            config.settings.solver.backend.name(),
            config.settings.adaptive.network,
            if config.settings.solver.trust_agent {
                "agent trusted"
            } else {
                "conservative"
            },
        );
        Self {
            model,
            environment,
            time_limit_ms: config.budget.time_limit.as_millis() as u64,
            theme: config.settings.ui.theme,
            selected: if config.settings.observer.enabled {
                0
            } else {
                1
            },
            scroll: 0,
            follow: true,
            help: false,
            panels: [
                Tail::new(paths.observer.join("reports.jsonl"), LogType::Observer),
                Tail::new(paths.adaptive.join("transcript.jsonl"), LogType::Adaptive),
                Tail::new(paths.input.join("baseline.log"), LogType::Baseline),
                Tail::new(paths.root.join("events.jsonl"), LogType::Events),
            ],
        }
    }

    pub fn poll_logs(&mut self) -> Result<bool> {
        self.panels[self.selected].poll()
    }

    pub fn lines(&self, height: usize) -> Vec<&str> {
        let tail = &self.panels[self.selected];
        let count = tail.lines.len() + usize::from(!tail.partial.is_empty());
        let start = if self.follow {
            count.saturating_sub(height)
        } else {
            self.scroll.min(count.saturating_sub(1))
        };
        tail.lines
            .iter()
            .map(String::as_str)
            .chain((!tail.partial.is_empty()).then_some(tail.partial.as_str()))
            .skip(start)
            .take(height)
            .collect()
    }

    pub fn key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Tab => {
                self.selected = (self.selected + 1) % TITLES.len();
                self.follow = true;
            }
            KeyCode::Up => {
                self.pop_follow();
                self.scroll = self.scroll.saturating_sub(1);
            }
            KeyCode::Down => {
                self.pop_follow();
                self.scroll += 1;
            }
            KeyCode::Home => {
                self.follow = false;
                self.scroll = 0;
            }
            KeyCode::End => self.follow = true,
            KeyCode::Char('f' | 'F') => {
                if self.follow {
                    self.pop_follow();
                } else {
                    self.follow = true;
                }
            }
            KeyCode::Char('t' | 'T') => {
                self.theme = match self.theme {
                    Theme::Auto => Theme::Dark,
                    Theme::Dark => Theme::Light,
                    Theme::Light => Theme::Auto,
                };
            }
            KeyCode::Char('?') => self.help = !self.help,
            KeyCode::Char('q' | 'Q') => return true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,
            _ => {}
        }
        false
    }

    fn pop_follow(&mut self) {
        if self.follow {
            self.scroll = self.panels[self.selected].lines.len().saturating_sub(10);
            self.follow = false;
        }
    }
}

#[derive(Clone, Copy)]
enum LogType {
    Observer,
    Adaptive,
    Baseline,
    Events,
}

struct Tail {
    path: PathBuf,
    kind: LogType,
    position: u64,
    pending: Vec<u8>,
    lines: VecDeque<String>,
    partial: String,
}

impl Tail {
    fn new(path: PathBuf, kind: LogType) -> Self {
        Self {
            path,
            kind,
            position: 0,
            pending: Vec::new(),
            lines: VecDeque::new(),
            partial: String::new(),
        }
    }

    fn poll(&mut self) -> Result<bool> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let length = file.metadata()?.len();
        if length == self.position {
            return Ok(false);
        }
        if length < self.position {
            self.position = 0;
            self.pending.clear();
        }
        let skip = if length - self.position > MAX_READ {
            self.position = length - MAX_READ;
            self.pending.clear();
            true
        } else {
            false
        };
        file.seek(SeekFrom::Start(self.position))?;
        let limit = MAX_READ.saturating_sub(self.pending.len() as u64).max(4096);
        let mut data = Vec::new();
        file.take(limit).read_to_end(&mut data)?;
        self.position += data.len() as u64;
        if skip {
            let first = data
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(data.len(), |position| position + 1);
            self.pending.extend_from_slice(&data[first..]);
        } else {
            self.pending.extend_from_slice(&data);
        }
        let processed = self
            .pending
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |index| index + 1);
        let records = self.pending.drain(..processed).collect::<Vec<_>>();
        if self.pending.len() > MAX_READ as usize {
            self.pending.clear();
        }
        for line in records.split_inclusive(|&byte| byte == b'\n') {
            if let Some(text) = log_line(self.kind, line) {
                self.append(&text);
            }
        }
        Ok(true)
    }

    fn append(&mut self, text: &str) {
        for line in text.split_inclusive('\n') {
            self.partial.extend(
                line.chars()
                    .filter(|&ch| ch == '\t' || !ch.is_control())
                    .take(3500),
            );
            if self.partial.len() > 16_384 {
                let cut = self.partial.floor_char_boundary(16_384);
                self.partial.truncate(cut);
            }
            if line.ends_with('\n') {
                self.lines.push_back(std::mem::take(&mut self.partial));
                if self.lines.len() > LOG_LINES {
                    self.lines.pop_front();
                }
            }
        }
    }
}

fn log_line(kind: LogType, bytes: &[u8]) -> Option<String> {
    if matches!(kind, LogType::Baseline) {
        return Some(String::from_utf8_lossy(bytes).into_owned());
    }
    let event = serde_json::from_slice::<Value>(bytes).ok()?;
    match kind {
        LogType::Observer => Some(format!("{}\n", event["text"].as_str()?)),
        LogType::Adaptive => match event["method"].as_str()? {
            "item/agentMessage/delta" | "item/commandExecution/outputDelta" => {
                Some(event["params"]["delta"].as_str()?.into())
            }
            "turn/completed" => Some("\n".into()),
            _ => None,
        },
        LogType::Events => {
            let label = event["type"].as_str()?;
            if label == "resource_sample" || label == "token_usage_updated" {
                return None;
            }
            let t = event["elapsed_ms"].as_u64().unwrap_or(0) as f64 / 1000.0;
            let mut line = format!("{t:7.2} s  {}", label.replace('_', " "));
            if let Some(lane) = event["lane"].as_str() {
                line.push_str(&format!(" · {lane}"));
            }
            if let Some(effects) = event["effects"].as_array() {
                for effect in effects {
                    if effect["type"] == "claim_changed" && effect["disposition"] == "revoked" {
                        line.push_str(&format!(" · claim {} revoked", effect["claim_id"]));
                    }
                }
            }
            line.push('\n');
            Some(line)
        }
        LogType::Baseline => unreachable!(),
    }
}
