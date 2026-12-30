mod app;
pub(crate) mod demo;
mod feed;
mod interaction;
mod outcome;
mod render;
pub(crate) mod setup;
mod tail;
mod text;
mod theme;

pub use app::History;
pub(crate) use outcome::write_outcome;
pub(crate) use render::{format::percent, gap_text};
pub(crate) use text::Lang;

/// Resolve display preferences once, before entering a prompt or switching threads.
#[derive(Clone, Copy)]
pub(crate) struct Preferences {
    pub lang: Lang,
    pub theme: crate::config::Theme,
}

impl Preferences {
    pub fn from_ui(ui: &crate::config::UiSettings) -> Self {
        Self {
            lang: Lang::from_setting(&ui.language),
            theme: ui.theme,
        }
    }

    pub fn load(language: Option<String>) -> Self {
        // Offline commands, including the tour, work even with a broken config.
        let mut ui = crate::config::Settings::load().unwrap_or_default().ui;
        if let Some(language) = language {
            ui.language = language;
        }
        Self::from_ui(&ui)
    }
}

use crate::{config::SolveConfig, runtime::Clock, session::SessionPaths};
use anyhow::{Context, Result};
use crossterm::{
    cursor::Show,
    event::{self, Event, KeyEventKind},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use rift_core::state::{SessionPhase, SolveSnapshot};
use std::{
    io::{self, IsTerminal, Stdout},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// An early reader exit is normal for short reports piped to tools such as head.
/// Solver output, active terminals and persistence have separate error policies.
pub(crate) fn write_report(render: impl FnOnce(&mut dyn io::Write) -> Result<()>) -> Result<()> {
    let mut out = io::stdout().lock();
    let result = render(&mut out).and_then(|_| Ok(io::Write::flush(&mut out)?));
    match result {
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            Ok(())
        }
        other => other,
    }
}

/// Keep the archive's copyable commands usable before users add bin/ to PATH.
pub(crate) fn command_name() -> &'static str {
    if std::env::args_os()
        .next()
        .is_some_and(|name| name == "./rift")
    {
        "./rift"
    } else {
        "rift"
    }
}

pub fn welcome() {
    let exe = command_name();
    let lang = Preferences::load(None).lang;
    println!(
        "RIFT  /  Algorithms on Demand    v{}\n",
        env!("CARGO_PKG_VERSION")
    );
    for (cmd, description) in [
        (
            "demo",
            lang.pick("Watch a real solve offline", "离线回放真实案例"),
        ),
        (
            "start --plan",
            lang.pick(
                "Preview downloads and settings offline",
                "离线查看下载与配置",
            ),
        ),
        (
            "start [model.mps]",
            lang.pick(
                "Set up and solve, or try the bundled example",
                "一键配置并求解，省略文件时运行内置示例",
            ),
        ),
        (
            "setup",
            lang.pick("Prepare the solver and Lean", "准备求解器和 Lean 环境"),
        ),
        ("login", lang.pick("Connect the agent", "登录 Codex")),
        (
            "solve model.mps",
            lang.pick("Solve your model", "求解自己的模型"),
        ),
        ("doctor", lang.pick("Check local readiness", "检查本地环境")),
        (
            "runs list",
            lang.pick(
                "Find and verify saved solutions",
                "查找记录并复核已保存的解",
            ),
        ),
    ] {
        println!("  {exe} {cmd:<20}{description}");
    }
    println!(
        "\n{exe} --help   {}",
        lang.pick(
            "Live solves use remote inference.",
            "实际求解会使用远端模型推理。"
        )
    );
}

pub fn enabled(config: &SolveConfig) -> bool {
    config.settings.ui.enabled && io::stdin().is_terminal() && io::stdout().is_terminal()
}

pub struct Live {
    pub paths: SessionPaths,
    pub config: Arc<SolveConfig>,
    pub snapshots: watch::Receiver<SolveSnapshot>,
    pub saved: watch::Receiver<bool>,
    pub history: Arc<History>,
    pub clock: Clock,
    /// Closes the display without a key press, e.g. when the solve fails.
    pub stop: CancellationToken,
    pub request_cancel: CancellationToken,
}

pub fn run(live: Live) -> Result<()> {
    let mode = theme::Mode::resolve(live.config.settings.ui.theme);
    let mut screen = Screen::enter()?;
    let mut app = app::App::new(&live.paths, &live.config, mode);
    let refresh = Duration::from_secs_f64(1.0 / f64::from(live.config.settings.ui.refresh_hz));
    let mut last_draw = Instant::now() - refresh;
    let mut last_event = None;
    let mut last_clock = u64::MAX;
    let mut dirty = true;
    while !live.stop.is_cancelled() {
        let snapshot = live.snapshots.borrow().clone();
        let cancelled = live.request_cancel.is_cancelled();
        dirty |= app
            .interaction
            .update(snapshot.phase, cancelled, *live.saved.borrow());
        if cancelled && app.interaction == interaction::Interaction::Saved {
            break;
        }
        let elapsed = match &snapshot.termination {
            Some(_) if snapshot.phase == SessionPhase::Finished => snapshot.elapsed_ms,
            _ => live.clock.elapsed(),
        };
        dirty |= Some(snapshot.last_event) != last_event || elapsed / 1_000 != last_clock;
        if last_draw.elapsed() >= refresh {
            dirty |= app.poll()?;
            if dirty {
                let points = live.history.points();
                app.nodes = live.history.nodes().map(|v| v.to_string());
                screen
                    .terminal
                    .draw(|frame| render::draw(frame, &app, &snapshot, &points, elapsed))?;
                last_event = Some(snapshot.last_event);
                last_clock = elapsed / 1_000;
                dirty = false;
            }
            last_draw = Instant::now();
        }
        let timeout = refresh
            .saturating_sub(last_draw.elapsed())
            .min(Duration::from_millis(100));
        if event::poll(timeout)? {
            match event::read()? {
                Event::Key(key)
                    if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                {
                    use interaction::Action;
                    // The Controller can commit while poll() is waiting for a key.
                    app.interaction.update(
                        live.snapshots.borrow().phase,
                        live.request_cancel.is_cancelled(),
                        *live.saved.borrow(),
                    );
                    match app.interaction.key(key) {
                        Action::Close => break,
                        Action::Cancel => live.request_cancel.cancel(),
                        Action::Stay => {}
                        Action::Navigate => {
                            app.key(key);
                        }
                    }
                    dirty = true;
                }
                Event::Resize(_, _) => dirty = true,
                _ => {}
            }
        }
    }
    Ok(())
}

struct Screen {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl Screen {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode().context("enable terminal raw mode")?;
        let enter = (|| -> Result<Self> {
            execute!(io::stdout(), EnterAlternateScreen)?;
            let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
            terminal.hide_cursor()?;
            Ok(Self { terminal })
        })();
        if enter.is_err() {
            restore();
        }
        enter
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    let _ = terminal::disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
}
