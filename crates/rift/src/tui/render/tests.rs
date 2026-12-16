use super::*;
use crate::{
    config::Settings,
    session::SessionPaths,
    tui::{text::Lang, theme::Mode},
};
use clap::Parser;
use ratatui::{Terminal, backend::TestBackend};
use rift_core::{
    ModelId, SessionId,
    bounds::{Finite, ObjectiveSense},
    controller::Controller,
    event::{Event, EventEnvelope, Lane},
    state::ControllerConfig,
};

pub fn screen(app: &App, state: &SolveSnapshot, width: u16, height: u16) -> (String, Palette) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal
        .draw(|frame| draw(frame, app, state, &[], 5_000))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..height {
        let mut skip = 0;
        for x in 0..width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let symbol = buffer[(x, y)].symbol();
            skip = unicode_width::UnicodeWidthStr::width(symbol).saturating_sub(1);
            text.push_str(symbol);
        }
        text.push('\n');
    }
    assert_eq!(buffer[(0, 0)].bg, Palette::from(app.mode).background);
    (text, Palette::from(app.mode))
}

fn running(controller: &mut Controller, id: SessionId) -> SolveSnapshot {
    for (index, event) in [
        Event::SessionStarted,
        Event::LaneStarted {
            lane: Lane::Baseline,
        },
        Event::LaneStarted {
            lane: Lane::Adaptive,
        },
    ]
    .into_iter()
    .enumerate()
    {
        controller
            .apply(EventEnvelope {
                id: rift_core::EventId(index as u64 + 1),
                session_id: id,
                elapsed_ms: index as u64 * 10,
                event,
            })
            .expect("event");
    }
    controller.snapshot().clone()
}

#[test]
fn every_layout_renders_in_both_themes_and_languages() -> anyhow::Result<()> {
    let args = crate::cli::Cli::try_parse_from(["rift", "fixture.mps"])?;
    let config = Settings::default().resolve(args.solve)?;
    let temp = tempfile::tempdir()?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, false)?;
    let mut controller = Controller::new(
        id,
        ControllerConfig {
            model_id: ModelId::of(b"fixture"),
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: Finite::ZERO,
            time_limit_ms: 10_000,
        },
    )?;
    let preparing = controller.snapshot().clone();
    let state = running(&mut controller, id);
    for mode in [Mode::Dark, Mode::Light] {
        for lang in [Lang::En, Lang::Zh] {
            let mut app = App::new(&paths, &config, mode);
            app.lang = lang;
            let (rift, baseline, observer) = match lang {
                Lang::En => ("A D A P T I V E", "B A S E L I N E", "O B S E R V E R"),
                Lang::Zh => ("自适应", "基线", "观察员"),
            };
            for (width, height) in [(160, 45), (100, 32)] {
                let (text, _) = screen(&app, &state, width, height);
                for label in ["R I F T", "fixture.mps", rift, baseline, observer] {
                    assert!(
                        text.contains(label),
                        "{mode:?} {lang:?} {width}x{height}: {label}\n{text}"
                    );
                }
            }
            for (width, height) in [(76, 24)] {
                let (text, _) = screen(&app, &state, width, height);
                let (rift, baseline) = match lang {
                    Lang::En => ("Adaptive", "Baseline"),
                    Lang::Zh => ("自适应", "基线"),
                };
                for label in ["R I F T", "fixture.mps", rift, baseline] {
                    assert!(
                        text.contains(label),
                        "{mode:?} {lang:?} {width}x{height}: {label}\n{text}"
                    );
                }
            }
            let (text, _) = screen(&app, &preparing, 120, 36);
            assert!(
                text.contains(app.lang.pick("Invent how", "发明求解")),
                "{text}"
            );
            let (text, _) = screen(&app, &state, 38, 10);
            assert!(text.contains("RIFT"), "{text}");
            for view in View::ALL {
                app.view = view;
                app.help = view == View::Timeline;
                screen(&app, &state, 120, 36);
            }
        }
    }
    Ok(())
}

#[test]
fn proof_notes_and_checks_are_visible_without_observer() -> anyhow::Result<()> {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::json;
    let args = crate::cli::Cli::try_parse_from(["rift", "fixture.mps", "--no-observer"])?;
    let config = Settings::default().resolve(args.solve)?;
    let temp = tempfile::tempdir()?;
    let paths = SessionPaths::create(temp.path(), SessionId(uuid::Uuid::new_v4()), false)?;
    let mut app = App::new(&paths, &config, Mode::Dark);
    app.lang = Lang::Zh;
    let (mut state, _) = scenario(&mut app);
    let feed = crate::runtime::proof_updates::Publisher::default();
    let mut reader = feed.subscribe();
    feed.research(
        130_000,
        &json!({"type":"item/completed", "kind":"agentMessage",
            "text":"Adaptive 漏算了矩形 16，需重新枚举。"}),
    );
    feed.draft(
        132_000,
        &json!({"operation":"prefetch","status":"resolved","fact_hits":5}),
    );
    feed.draft(133_000, &json!({"operation":"verify","status":"accepted"}));
    assert!(app.proof.poll(&mut reader, app.lang, state.objective_sense));
    assert!(!app.proof.poll(&mut reader, app.lang, state.objective_sense));
    for (width, height) in [(76, 24), (100, 32), (160, 45)] {
        let (overview, _) = screen(&app, &state, width, height);
        for text in ["Proof", "矩形 16", "草稿核验", "5 证明"] {
            assert!(overview.contains(text), "{overview}");
        }
        assert!(!overview.contains("正式核验通过"));
    }
    state.effective.gap = rift_core::bounds::Gap::Finite(Finite::ZERO);
    state.effective.dual.as_mut().unwrap().trust = rift_core::claim::TrustLevel::AgentReported;
    let (overview, _) = screen(&app, &state, 76, 24);
    assert!(overview.contains("0 %  候选") && !overview.contains("0 %  ✓"));
    app.key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
    assert_eq!(app.view, View::Proof);
    let (log, _) = screen(&app, &state, 100, 32);
    assert!(
        log.contains("论证复核") && log.contains("复用 5 条求解事实"),
        "{log}"
    );
    state.proof.goal = Some(rift_core::proof::ProofGoal {
        session_id: state.session_id,
        policy_id: None,
        id: 1,
        model_id: state.model_id,
        issued_seq: rift_core::EventId(116),
        trigger: rift_core::ClaimId(102),
        anchor: None,
        requested: Some("14708529/10000".into()),
    });
    assert!(
        screen(&app, &state, 76, 24)
            .0
            .contains("G1 · 目标值 ≥ 1470.8529")
    );
    state.objective_sense = ObjectiveSense::Maximize;
    state.proof.goal.as_mut().unwrap().requested = Some("1/3".into());
    assert!(screen(&app, &state, 76, 24).0.contains("G1 · 目标值 ≤ 1/3"));
    Ok(())
}

/// Builds a mid-run snapshot: both lanes improving, the agent holding the incumbent.
pub fn scenario(app: &mut App) -> (SolveSnapshot, Vec<Point>) {
    use rift_core::{
        ArtifactId, ClaimId,
        claim::Claim,
        miplib::{SolutionQuality, VerificationResult, VerifiedSolution},
    };
    enum Step {
        Event(Event),
        Primal(Lane, f64),
        Dual(f64),
    }
    let id = SessionId(uuid::Uuid::new_v4());
    let model_id = ModelId::of(b"fixture");
    let mut controller = Controller::new(
        id,
        ControllerConfig {
            model_id,
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: Finite::try_from(1e-4).unwrap(),
            time_limit_ms: 600_000,
        },
    )
    .unwrap();
    let steps = [
        (0, Step::Event(Event::SessionStarted)),
        (20, Step::Event(Event::LaneStarted { lane: Lane::Baseline })),
        (800, Step::Event(Event::LaneStarted { lane: Lane::Adaptive })),
        (2_000, Step::Dual(3_120.0)),
        (3_400, Step::Event(Event::AdaptiveModelSelected { model: "gpt-6.2-sol".into() })),
        (9_000, Step::Primal(Lane::Baseline, 5_210.0)),
        (31_000, Step::Primal(Lane::Baseline, 4_660.0)),
        (40_000, Step::Dual(3_640.0)),
        (74_000, Step::Primal(Lane::Baseline, 4_388.5)),
        (90_000, Step::Dual(3_870.0)),
        (96_000, Step::Primal(Lane::Adaptive, 4_102.0)),
        (141_000, Step::Primal(Lane::Adaptive, 4_015.25)),
        (150_000, Step::Dual(4_002.6)),
        (152_000, Step::Event(Event::BaselineStatusReported { native_status: "branch-and-bound · 3,812 nodes".into() })),
        (160_000, Step::Event(Event::ObserverReport {
            text: "The agent found a Lagrangian heuristic that beat the solver's incumbent by 8.5 %. The dual bound is moving slowly; the gap is 0.31 % against a 0.01 % target.".into(),
            source: "observer".into(),
        })),
    ];
    let mut next = 0u64;
    let mut points = Vec::new();
    let mut apply = |controller: &mut Controller, ms: u64, event: Event| {
        next += 1;
        let envelope = EventEnvelope {
            id: rift_core::EventId(next),
            session_id: id,
            elapsed_ms: ms,
            event,
        };
        let effects = controller.apply(envelope.clone()).unwrap();
        let mut line = serde_json::to_value(&envelope).unwrap();
        line["effects"] = serde_json::to_value(&effects).unwrap();
        app.feeds.timeline.push_line(line.to_string().as_bytes());
        points.push(Point::from(controller.snapshot()));
        next
    };
    for (ms, step) in steps {
        match step {
            Step::Event(event) => {
                apply(&mut controller, ms, event);
            }
            Step::Dual(value) => {
                let claim = Claim::DualBound {
                    value: Finite::try_from(value).unwrap(),
                    evidence: None,
                };
                apply(
                    &mut controller,
                    ms,
                    Event::ClaimReceived {
                        lane: Lane::Baseline,
                        claim,
                    },
                );
            }
            Step::Primal(lane, value) => {
                let artifact = ArtifactId::of(&value.to_le_bytes());
                let claim = Claim::PrimalSolution { solution: artifact };
                let claim_id = apply(&mut controller, ms, Event::ClaimReceived { lane, claim });
                let result = VerificationResult::Accepted {
                    solution: VerifiedSolution {
                        model_id,
                        artifact_id: artifact,
                        quality: SolutionQuality {
                            objective: Finite::try_from(value).unwrap(),
                            max_bound_violation: Finite::ZERO,
                            max_row_violation: Finite::ZERO,
                            max_integrality_violation: Finite::ZERO,
                        },
                    },
                };
                apply(
                    &mut controller,
                    ms + 40,
                    Event::SolutionVerified {
                        claim_id: ClaimId(claim_id),
                        submitted_artifact: artifact,
                        result,
                    },
                );
            }
        }
    }
    (controller.snapshot().clone(), points)
}

#[test]
#[ignore = "writes frames for visual review: RIFT_TUI_DUMP=dir cargo test -- --ignored dump"]
fn dump_frames() {
    let dir = std::env::var("RIFT_TUI_DUMP").unwrap_or_else(|_| "/tmp/rift-tui".into());
    std::fs::create_dir_all(&dir).unwrap();
    let args =
        crate::cli::Cli::try_parse_from(["rift", "knapsack.mps", "--time-limit", "600"]).unwrap();
    let config = Settings::default().resolve(args.solve).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let paths = SessionPaths::create(temp.path(), SessionId(uuid::Uuid::new_v4()), false).unwrap();
    std::fs::write(
        paths.input.join("baseline.log"),
        "Running HiGHS 1.16.0\nPresolving model\n  B&B tree  nodes 3812  gap 0.31%\n",
    )
    .unwrap();
    std::fs::write(
        paths.adaptive.join("transcript.jsonl"),
        concat!(
            r#"{"method":"turn/started","params":{"turn":{}},"emittedAtMs":1000}"#, "\n",
            r#"{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m1","text":"I'll inspect the structure first: 134 items, 66 knapsack rows.","startedAtMs":2000,"completedAtMs":3000}},"emittedAtMs":3000}"#, "\n",
            r#"{"method":"item/completed","params":{"item":{"type":"commandExecution","id":"c1","command":"/bin/zsh -c 'python inspect_model.py'","exitCode":0,"aggregatedOutput":"rows 615388\ncols 17956\nbinaries 17822\n","startedAtMs":4000,"completedAtMs":9400}},"emittedAtMs":9400}"#, "\n",
            r#"{"method":"item/completed","params":{"item":{"type":"reasoning","id":"r1","startedAtMs":9500,"completedAtMs":18200}},"emittedAtMs":18200}"#, "\n",
            r#"{"method":"item/completed","params":{"item":{"type":"fileChange","id":"f1","changes":[{"path":"/x/adaptive/workspace/lagrangian.py"}],"startedAtMs":18300,"completedAtMs":18400}},"emittedAtMs":18400}"#, "\n",
            r#"{"method":"item/started","params":{"item":{"type":"commandExecution","id":"c2","command":"/bin/zsh -c 'python lagrangian.py --rounds 400'","startedAtMs":150000}},"emittedAtMs":150000}"#, "\n",
            r#"{"method":"item/commandExecution/outputDelta","params":{"itemId":"c2","delta":"round 212  lb 3998.1  ub 4015.25\n"},"emittedAtMs":158000}"#, "\n",
        ),
    )
    .unwrap();
    for (mode, lang, suffix) in [(Mode::Dark, Lang::En, "en"), (Mode::Light, Lang::Zh, "zh")] {
        let mut app = App::new(&paths, &config, mode);
        app.lang = lang;
        app.feeds.timeline = crate::tui::feed::Timeline::new(lang == Lang::Zh);
        app.poll().unwrap();
        let (state, points) = scenario(&mut app);
        for (width, height) in [(160, 45), (100, 32), (76, 24)] {
            for view in View::ALL {
                app.view = view;
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal
                    .draw(|frame| draw(frame, &app, &state, &points, 162_000))
                    .unwrap();
                let buffer = terminal.backend().buffer();
                let mut text = String::new();
                for y in 0..height {
                    let mut skip = 0;
                    for x in 0..width {
                        if skip > 0 {
                            skip -= 1;
                            continue;
                        }
                        let symbol = buffer[(x, y)].symbol();
                        skip = unicode_width::UnicodeWidthStr::width(symbol).saturating_sub(1);
                        text.push_str(symbol);
                    }
                    text.push('\n');
                }
                std::fs::write(
                    format!("{dir}/{suffix}-{width}x{height}-{view:?}.txt"),
                    text,
                )
                .unwrap();
            }
        }
    }
}

#[test]
#[ignore = "writes an ANSI frame: RIFT_TUI_DUMP=dir cargo test -- --ignored ansi"]
fn ansi_frames() {
    use ratatui::style::Color;
    let dir = std::env::var("RIFT_TUI_DUMP").unwrap_or_else(|_| "/tmp/rift-tui".into());
    std::fs::create_dir_all(&dir).unwrap();
    let args =
        crate::cli::Cli::try_parse_from(["rift", "knapsack.mps", "--time-limit", "600"]).unwrap();
    let config = Settings::default().resolve(args.solve).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let paths = SessionPaths::create(temp.path(), SessionId(uuid::Uuid::new_v4()), false).unwrap();
    for (mode, name) in [(Mode::Dark, "dark"), (Mode::Light, "light")] {
        let mut app = App::new(&paths, &config, mode);
        app.lang = Lang::En;
        let (state, points) = scenario(&mut app);
        let (width, height) = (150, 44);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, &app, &state, &points, 162_000))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..height {
            let mut skip = 0;
            for x in 0..width {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let cell = &buffer[(x, y)];
                let rgb = |c: Color| match c {
                    Color::Rgb(r, g, b) => (r, g, b),
                    _ => (128, 128, 128),
                };
                let (fr, fg, fb) = rgb(cell.fg);
                let (br, bg, bb) = rgb(cell.bg);
                let bold = if cell.modifier.contains(ratatui::style::Modifier::BOLD) {
                    "1;"
                } else {
                    ""
                };
                out.push_str(&format!(
                    "\x1b[{bold}38;2;{fr};{fg};{fb};48;2;{br};{bg};{bb}m{}",
                    cell.symbol()
                ));
                skip = unicode_width::UnicodeWidthStr::width(cell.symbol()).saturating_sub(1);
            }
            out.push_str("\x1b[0m\n");
        }
        std::fs::write(format!("{dir}/{name}.ansi"), out).unwrap();
    }
}
