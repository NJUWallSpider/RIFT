use super::*;
use crate::tui::feed::{Mark, Who};
use rift_core::{claim::TrustLevel, event::BindingStatus, proof::ProofStatus, state::SessionPhase};

#[test]
fn guided_tour_preserves_decision_and_rewind() -> Result<()> {
    let mut app = app(Lang::En, Mode::Dark);
    let mut r = Recording::load(&app.info)?;
    let (retry, _) = r.seek(&mut app, 41_661);
    assert_eq!(
        retry.binding.as_ref().unwrap().status,
        BindingStatus::Failed
    );
    let (goal, history) = r.seek(&mut app, 94_000);
    assert_eq!(goal.binding.as_ref().unwrap().revision, 2);
    assert_eq!(goal.statistics.accepted_solutions, 12);
    assert_eq!(goal.statistics.adaptive_tokens, 329_415);
    assert_eq!(goal.effective.dual.unwrap().value.get(), 1.0);
    assert_eq!(goal.display_bounds().dual.unwrap().value.get(), 0.);
    assert_eq!(goal.display_bounds().gap.finite().unwrap().get(), 1.);
    assert!(goal.termination.is_none());
    assert_eq!(
        history.last().unwrap().values[crate::tui::app::GAP],
        Some(1.)
    );
    assert!(
        !app.feeds
            .entries()
            .any(|e| e.id == 45 && e.mark == Mark::Accepted)
    );
    assert!(
        app.feeds
            .entries()
            .any(|e| e.id == 46 && e.who == Who::Controller)
    );
    let (submitted, _) = r.seek(&mut app, 331_163);
    assert_eq!(submitted.proof.status, ProofStatus::Replaying);
    assert!(submitted.termination.is_none());
    let (accepted, _) = r.seek(&mut app, 331_429);
    let bounds = accepted.display_bounds();
    assert_eq!(bounds.dual.unwrap().value.get(), 0.9999);
    assert_eq!(bounds.gap.finite().unwrap().get(), 0.0001);
    assert_eq!(
        accepted.termination.as_ref().unwrap().trust,
        Some(TrustLevel::LeanReplayed)
    );
    let outcome = accepted.proof.replay.as_ref().unwrap();
    assert_eq!(
        (
            outcome.total_ms,
            outcome.native_axiom_count,
            outcome.solver_premise_count
        ),
        (265, 5, 0)
    );
    assert_eq!(r.seek(&mut app, 331_920).0.phase, SessionPhase::Finished);
    let (start, _) = r.seek(&mut app, 0);
    assert!(start.binding.is_none());
    assert!(app.feeds.entries().all(|e| e.ms == 0));
    assert!(app.feeds.baseline.0.is_empty());
    assert!(!app.poll()?);
    Ok(())
}

#[test]
fn observer_uses_the_same_evidence_as_the_dashboard() -> Result<()> {
    use crate::agent::observer::summary;
    let mut app = app(Lang::En, Mode::Dark);
    let mut r = Recording::load(&app.info)?;
    for ms in [94_000, 331_163] {
        let (state, _) = r.seek(&mut app, ms);
        let text = summary(state, "en", ms);
        assert!(
            text.contains("Effective dual 0.") && text.contains("Agent reported 1"),
            "{text}"
        );
        let zh = summary(state, "zh", ms);
        assert!(
            zh.contains("对偶界 0") && zh.contains("Agent 报告 1"),
            "{zh}"
        );
        assert!(zh.contains("间隙 100%") && zh.contains("≥ 0.9999"), "{zh}");
        let mut pending = state.clone();
        pending.proof.status = ProofStatus::Verified;
        assert!(summary(&pending, "zh", ms).contains("等待终止判定"));
        pending.no_verify = true;
        assert!(summary(&pending, "zh", ms).contains("未证报告 1"));
    }
    let (accepted, _) = r.seek(&mut app, 331_429);
    let text = summary(accepted, "en", 331_429);
    assert!(
        text.contains("Effective dual 0.9999.") && !text.contains("Agent reported 1"),
        "{text}"
    );
    Ok(())
}

#[test]
fn playback_controls_use_recorded_clock() {
    let mut p = Playback::default();
    for c in CHAPTERS {
        assert_eq!(p.elapsed(), c.at);
        assert!(p.handle(KeyCode::Right));
        let time = p.elapsed();
        p.tick(Duration::from_secs(30));
        assert_eq!(p.elapsed(), time);
    }
    assert!(p.finished());
    p.handle(KeyCode::Char(' '));
    assert_eq!(p.elapsed(), 0);
    p.handle(KeyCode::Char('+'));
    p.tick(Duration::from_millis(1100));
    assert_eq!(p.elapsed(), 387);
    p.handle(KeyCode::Left);
    assert_eq!(p.elapsed(), 0);
    assert!(p.paused);
    assert!(!p.handle(KeyCode::Char('q')));
}

#[test]
fn provisional_projection_handles_maximization_unknown_and_unverified_cases() -> Result<()> {
    use rift_core::bounds::{Gap, ObjectiveSense};
    let mut app = app(Lang::En, Mode::Dark);
    let mut r = Recording::load(&app.info)?;
    let mut s = r.seek(&mut app, 94_000).0.clone();
    s.objective_sense = ObjectiveSense::Maximize;
    s.effective.primal.as_mut().unwrap().bound.value = (-2.).try_into()?;
    s.baseline.dual.as_mut().unwrap().value = (-1.).try_into()?;
    assert_eq!(s.display_bounds().gap.finite().unwrap().get(), 0.5);
    s.effective.primal.as_mut().unwrap().bound.value = 0.0.try_into()?;
    s.baseline.dual.as_mut().unwrap().value = 1.0.try_into()?;
    assert_eq!(s.display_bounds().gap, Gap::Infinite);
    s.effective.gap = Gap::Unknown;
    assert_eq!(s.display_bounds().gap, Gap::Unknown);
    s.baseline.dual = None;
    assert!(s.display_bounds().dual.is_none());
    s.no_verify = true;
    assert_eq!(s.display_bounds().dual, s.effective.dual.map(Into::into));
    Ok(())
}

#[test]
fn compact_tour_and_claim_status_stay_readable() -> Result<()> {
    use crate::tui::render::tests::screen;
    for (lang, mode) in [(Lang::En, Mode::Dark), (Lang::Zh, Mode::Light)] {
        let mut app = app(lang, mode);
        let mut r = Recording::load(&app.info)?;
        for c in CHAPTERS {
            app.replay = Some(Playback {
                position: c.show,
                ..Playback::default()
            });
            let (s, _) = r.seek(&mut app, c.at);
            let (frame, _) = screen(&app, s, 40, 12);
            assert!(frame.contains("markshare2"), "{frame}");
            assert!(
                frame.contains(lang.pick(c.compact.0, c.compact.1)),
                "{frame}"
            );
            assert!(frame.contains(lang.pick("Q Exit", "Q 退出")), "{frame}");
        }
        let (s, _) = r.seek(&mut app, 94_000);
        let (frame, _) = screen(&app, s, 104, 29);
        for term in [
            "100%",
            "0.9999",
            lang.pick("Awaiting proof", "等待证明"),
            lang.pick("claim 1", "报告 1"),
        ] {
            assert!(frame.contains(term), "missing {term} in {frame}");
        }
        let (s, _) = r.seek(&mut app, 331_429);
        let (frame, _) = screen(&app, s, 104, 29);
        assert!(frame.contains("0.01%") && frame.contains("265 ms"));
    }
    Ok(())
}

/// Export the actual terminal cell grid for the README animation and visual review.
#[test]
#[ignore = "write offline replay frames to RIFT_TUI_DUMP"]
fn export_demo_frames() -> Result<()> {
    use ratatui::{
        Terminal,
        backend::TestBackend,
        style::{Color, Modifier},
    };
    use std::{fs, path::PathBuf};
    use unicode_width::UnicodeWidthStr;
    let output = PathBuf::from(std::env::var("RIFT_TUI_DUMP")?);
    fs::create_dir_all(&output)?;
    for (mode, lang, w, h, step) in [
        (Mode::Dark, Lang::En, 104, 29, 500),
        (Mode::Light, Lang::Zh, 104, 29, 500),
        (Mode::Dark, Lang::Zh, 80, 24, 4000),
        (Mode::Light, Lang::En, 76, 24, 4000),
        (Mode::Dark, Lang::En, 40, 12, 4000),
        (Mode::Light, Lang::Zh, 50, 17, 4000),
        (Mode::Dark, Lang::En, 140, 38, 4000),
    ] {
        let mut app = app(lang, mode);
        let mut recording = Recording::load(&app.info)?;
        let mut terminal = Terminal::new(TestBackend::new(w, h))?;
        let positions = (0..35700)
            .step_by(step)
            .chain(CHAPTERS.iter().map(|c| c.show))
            .collect::<std::collections::BTreeSet<_>>();
        for position in positions {
            let play = Playback {
                position,
                ..Playback::default()
            };
            app.replay = Some(play);
            let ms = play.elapsed();
            let (snapshot, points) = recording.seek(&mut app, ms);
            let frame = terminal.draw(|f| render::draw(f, &app, snapshot, points, ms))?;
            let buffer = frame.buffer;
            let rgb = |c| match c {
                Color::Rgb(r, g, b) => ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
                _ => 0,
            };
            let mut text = String::new();
            let mut rows = vec![];
            for y in 0..h {
                let mut x = 0;
                let mut cells = vec![];
                while x < w {
                    let cell = &buffer[(x, y)];
                    let s = cell.symbol();
                    text.push_str(s);
                    let width = s.width().max(1) as u16;
                    cells.push((
                        x,
                        width,
                        s,
                        rgb(cell.fg),
                        rgb(cell.bg),
                        cell.modifier.contains(Modifier::BOLD),
                    ));
                    x += width;
                }
                rows.push(cells);
                text.push('\n');
            }
            let name = output.join(format!("{lang:?}-{mode:?}-{w}x{h}-{position:05}"));
            fs::write(name.with_extension("txt"), text)?;
            if w == 104 {
                fs::write(name.with_extension("json"), serde_json::to_vec(&rows)?)?;
            }
        }
    }
    Ok(())
}

#[test]
fn dashboard_uses_the_current_goal_clock_and_original_objective_sense() -> Result<()> {
    use crate::tui::{app::View, render::tests::screen_at};
    for lang in [Lang::En, Lang::Zh] {
        let mut app = app(lang, Mode::Dark);
        let mut r = Recording::load(&app.info)?;
        for (ms, stage, age) in [
            (94_000, lang.pick("no submission", "待提交"), "00:00"),
            (331_000, lang.pick("no submission", "待提交"), "03:57"),
            (331_163, lang.pick("submitted", "已提交"), "00:00"),
        ] {
            let (state, _) = r.seek(&mut app, ms);
            for (w, h) in [(40, 12), (80, 24), (140, 38)] {
                let frame = screen_at(&app, state, w, h, ms).0;
                for marker in [
                    "G45",
                    stage,
                    age,
                    lang.pick("checked", "已检查"),
                    lang.pick("LOWER BOUND", "可用下界"),
                ] {
                    assert!(frame.contains(marker), "missing {marker} at {ms}\n{frame}");
                }
                if w >= 80 {
                    assert!(
                        frame.contains("0.9999")
                            && frame.contains(lang.pick("Agent claim 1", "Agent 报告 1"))
                            && frame.contains("#2"),
                        "{frame}"
                    );
                }
            }
        }
        let (state, _) = r.seek(&mut app, 331_429);
        app.select(View::Proof);
        let frame = screen_at(&app, state, 40, 12, 331_429).0;
        assert!(
            frame
                .lines()
                .nth(3)
                .unwrap()
                .contains(lang.pick("SOLVED", "已达标")),
            "{frame}"
        );
        app.select(View::Overview);
        let mut state = r.seek(&mut app, 94_000).0.clone();
        state.objective_sense = rift_core::bounds::ObjectiveSense::Maximize;
        let frame = screen_at(&app, &state, 80, 24, 94_000).0;
        assert!(
            frame.contains(lang.pick("UPPER BOUND", "可用上界")) && frame.contains("≤ 0.9999"),
            "{frame}"
        );
        assert!(!frame.contains("03:57"));
    }
    Ok(())
}
