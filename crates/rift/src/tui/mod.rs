mod app;
mod feed;
mod proof;
mod render;
pub(crate) mod setup;
mod text;
mod theme;

pub use app::History;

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

pub fn enabled(config: &SolveConfig) -> bool {
    config.settings.ui.enabled && io::stdin().is_terminal() && io::stdout().is_terminal()
}

pub struct Live {
    pub paths: SessionPaths,
    pub config: Arc<SolveConfig>,
    pub snapshots: watch::Receiver<SolveSnapshot>,
    pub history: Arc<History>,
    pub proof_updates: watch::Receiver<crate::runtime::proof_updates::Updates>,
    pub clock: Clock,
    /// Closes the display without a key press, e.g. when the solve fails.
    pub stop: CancellationToken,
    pub request_cancel: CancellationToken,
}

pub fn run(mut live: Live) -> Result<()> {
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
        let elapsed = match &snapshot.termination {
            Some(_) if snapshot.phase == SessionPhase::Finished => snapshot.elapsed_ms,
            _ => live.clock.elapsed(),
        };
        dirty |= Some(snapshot.last_event) != last_event || elapsed / 1_000 != last_clock;
        if last_draw.elapsed() >= refresh {
            dirty |= app.poll()?;
            dirty |= app
                .proof
                .poll(&mut live.proof_updates, app.lang, snapshot.objective_sense);
            if dirty {
                let points = live.history.points();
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
                    if app.key(key) {
                        match on_quit(snapshot.phase) {
                            Quit::Close => break,
                            Quit::CancelSolve => live.request_cancel.cancel(),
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

#[derive(Debug, PartialEq, Eq)]
enum Quit {
    CancelSolve,
    Close,
}

/// While solving, Q asks the controller to stop; the finished screen then waits for another Q.
fn on_quit(phase: SessionPhase) -> Quit {
    if phase == SessionPhase::Finished {
        Quit::Close
    } else {
        Quit::CancelSolve
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitting_cancels_a_running_solve_and_closes_a_finished_one() {
        for phase in [
            SessionPhase::Preparing,
            SessionPhase::Running,
            SessionPhase::Finalizing,
        ] {
            assert_eq!(on_quit(phase), Quit::CancelSolve);
        }
        assert_eq!(on_quit(SessionPhase::Finished), Quit::Close);
    }
}
