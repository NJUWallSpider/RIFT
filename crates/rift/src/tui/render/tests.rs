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
    event::{AgentKind, BindingStatus, Event, EventEnvelope, Lane, ModelBinding, TokenUsage},
    state::ControllerConfig,
};

pub fn screen(app: &App, state: &SolveSnapshot, width: u16, height: u16) -> (String, Palette) {
    screen_at(app, state, width, height, 5_000)
}

pub fn screen_at(
    app: &App,
    state: &SolveSnapshot,
    width: u16,
    height: u16,
    ms: u64,
) -> (String, Palette) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal
        .draw(|frame| draw(frame, app, state, &[], ms))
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
fn disabled_baseline_explains_why_the_solver_log_is_empty() -> anyhow::Result<()> {
    let args = crate::cli::Cli::try_parse_from(["rift", "fixture.mps", "--no-baseline"])?;
    let config = Settings::default().resolve(args.solve)?;
    let temp = tempfile::tempdir()?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, false)?;
    let mut controller = Controller::new(
        id,
        ControllerConfig {
            no_baseline: true,
            no_verify: false,
            model_id: ModelId::of(b"fixture"),
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: Finite::ZERO,
            time_limit_ms: 10_000,
        },
    )?;
    controller.apply(controller.envelope(Event::SessionStarted, 0))?;
    let mut app = App::new(&paths, &config, Mode::Dark);
    for lang in [Lang::Zh, Lang::En] {
        app.lang = lang;
        for view in [View::Overview, View::Baseline] {
            app.view = view;
            let (screen, _) = screen(&app, controller.snapshot(), 100, 32);
            assert!(
                screen.contains("--no-baseline")
                    && screen.contains(lang.pick("disabled", "已关闭")),
                "{screen}"
            );
        }
    }
    Ok(())
}

#[test]
fn every_layout_renders_in_both_themes_and_languages() -> anyhow::Result<()> {
    let args = crate::cli::Cli::try_parse_from([
        "rift",
        "fixture.mps",
        "--baseline-threads",
        "2",
        "--adaptive-threads",
        "6",
    ])?;
    let config = Settings::default().resolve(args.solve)?;
    let temp = tempfile::tempdir()?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, false)?;
    let mut controller = Controller::new(
        id,
        ControllerConfig {
            no_baseline: false,
            no_verify: false,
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
                Lang::En => ("Adaptive", "Baseline", "Observer"),
                Lang::Zh => ("自适应", "基线", "观察员"),
            };
            for (width, height) in [(160, 45), (100, 32)] {
                let (text, _) = screen(&app, &state, width, height);
                let counts = lang.pick("2 threads", "2 线程");
                assert!(text.contains(lang.pick("6 threads", "6 线程")), "{text}");
                for label in ["RIFT", "fixture.mps", rift, baseline, observer, counts] {
                    assert!(
                        text.contains(label),
                        "{mode:?} {lang:?} {width}x{height}: {label}\n{text}"
                    );
                }
            }
            let mut direct = state.clone();
            direct.no_verify = true;
            let (text, _) = screen(&app, &direct, 160, 45);
            assert!(
                text.contains(lang.pick("Proofs off", "证明已关闭")),
                "{text}"
            );
            assert!(text.contains("MIPLIB"), "{text}");
            assert!(
                !text.contains(lang.pick("Model binding", "模型绑定")),
                "{text}"
            );
            for (width, height) in [(76, 24)] {
                let (text, _) = screen(&app, &state, width, height);
                let (rift, baseline) = match lang {
                    Lang::En => ("Adaptive", "Baseline"),
                    Lang::Zh => ("自适应", "基线"),
                };
                for label in ["RIFT", "fixture.mps", rift, baseline] {
                    assert!(
                        text.contains(label),
                        "{mode:?} {lang:?} {width}x{height}: {label}\n{text}"
                    );
                }
            }
            let (text, _) = screen(&app, &preparing, 120, 36);
            assert!(
                text.contains(app.lang.pick("Algorithms on Demand", "按需设计算法")),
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
fn blocked_goal_is_visible_without_overwriting_lane_or_proof_status() -> anyhow::Result<()> {
    let args = crate::cli::Cli::try_parse_from(["rift", "fixture.mps"])?;
    let config = Settings::default().resolve(args.solve)?;
    let temp = tempfile::tempdir()?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, false)?;
    let mut controller = Controller::new(
        id,
        ControllerConfig {
            no_baseline: false,
            no_verify: false,
            model_id: ModelId::of(b"fixture"),
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: Finite::ZERO,
            time_limit_ms: 10_000,
        },
    )?;
    running(&mut controller, id);
    for (event, en, zh) in [
        (Event::AdaptiveBlocked { block: 1 }, "blocked", "阻塞中"),
        (Event::AdaptiveIdle { block: 1 }, "resuming", "恢复中"),
        (Event::AdaptiveResumed { block: 1 }, "running", "运行中"),
        (Event::AdaptiveBlocked { block: 2 }, "blocked", "阻塞中"),
    ] {
        controller.apply(controller.envelope(event, 1000))?;
        let state = controller.snapshot();
        for (lang, label) in [(Lang::En, en), (Lang::Zh, zh)] {
            let mut app = App::new(&paths, &config, Mode::Dark);
            app.lang = lang;
            app.feeds.transcript.thinking = true;
            for (w, h) in [(40, 16), (76, 24), (90, 32), (144, 40)] {
                let (text, _) = screen(&app, state, w, h);
                assert!(text.contains(label), "{text}");
                if en != "running" {
                    assert!(text.contains("00:04"), "{text}");
                    assert!(!text.contains(lang.pick("thinking…", "思考中…")), "{text}");
                } else {
                    assert!(
                        text.contains(if w < 80 {
                            "↻ 1"
                        } else {
                            lang.pick("resumes 1", "已恢复 1")
                        }),
                        "{text}"
                    );
                }
                if let Ok(dir) = std::env::var("RIFT_TUI_DUMP") {
                    std::fs::write(
                        std::path::Path::new(&dir).join(format!("goal-{en}-{lang:?}-{w}.txt")),
                        text,
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn binding_and_proof_finish_are_independent_of_the_observer() -> anyhow::Result<()> {
    let args = crate::cli::Cli::try_parse_from(["rift", "fixture.mps"])?;
    let config = Settings::default().resolve(args.solve)?;
    let temp = tempfile::tempdir()?;
    let paths = SessionPaths::create(temp.path(), SessionId(uuid::Uuid::new_v4()), false)?;
    for lang in [Lang::En, Lang::Zh] {
        let mut app = App::new(&paths, &config, Mode::Dark);
        app.lang = lang;
        app.feeds.timeline = crate::tui::feed::Timeline::new(lang == Lang::Zh);
        let (mut state, _) = scenario(&mut app);
        app.feeds.transcript.message = "SOLVING".into();
        for observer in [false, true] {
            app.info.observer = observer;
            for (width, height) in [
                (160, 45),
                (132, 28),
                (100, 32),
                (80, 24),
                (76, 24),
                (40, 12),
            ] {
                let (text, _) = screen(&app, &state, width, height);
                assert!(text.contains(lang.pick("matched", "一致")), "{text}");
                app.select(View::Proof);
                let (detail, _) = screen(&app, &state, width, height);
                for label in ["Demand.base", "#2", lang.pick("matched", "一致"), "PASS"] {
                    assert!(
                        detail.contains(label),
                        "{label} in {width}x{height}\n{detail}"
                    );
                }
                app.select(View::Overview);
                if width >= 76 {
                    assert!(text.contains("SOLVING"), "{text}");
                }
                assert!(!text.contains(lang.pick("Proof accepted", "证明已验收")));
                assert!(
                    text.contains(lang.pick("BEST", "最佳可行解"))
                        && text.contains(lang.pick("LOWER BOUND", "可用下界")),
                    "{text}"
                );
            }
        }
        let (text, _) = screen(&app, &state, 160, 40);
        assert!(text.contains("SOLVING") && text.contains("24.0k"));
        state.proof.status = rift_core::proof::ProofStatus::Rejected;
        state.proof.last_error = Some("forbidden_axiom".into());
        assert!(screen(&app, &state, 160, 45).0.contains("forbidden_axiom"));
        state.proof.last_error = None;
        state.proof.status = rift_core::proof::ProofStatus::Verified;
        state.proof_finished_ms = Some(4_500);
        assert!(
            screen(&app, &state, 100, 32)
                .0
                .contains(lang.pick("Proof accepted", "证明已验收"))
        );
        app.view = View::Timeline;
        assert!(
            screen(&app, &state, 120, 40)
                .0
                .contains(lang.pick("binding", "绑定"))
        );
    }
    Ok(())
}

#[test]
fn summary_uses_the_actual_decision_even_if_a_proof_exists() -> anyhow::Result<()> {
    use rift_core::{
        claim::TrustLevel::*,
        state::{Termination, TerminationReason::*},
    };
    let args = crate::cli::Cli::try_parse_from(["rift", "case.mps"])?;
    let temp = tempfile::tempdir()?;
    let paths = SessionPaths::create(temp.path(), SessionId(uuid::Uuid::new_v4()), false)?;
    let mut app = App::new(
        &paths,
        &Settings::default().resolve(args.solve)?,
        Mode::Light,
    );
    app.lang = Lang::En;
    let (mut state, _) = scenario(&mut app);
    state.phase = SessionPhase::Finished;
    for (reason, trust, label) in [
        (Optimal, Some(SolverReported), "Baseline · solver result"),
        (Infeasible, Some(SolverReported), "INFEASIBLE"),
        (Unbounded, Some(SolverReported), "UNBOUNDED"),
        (Optimal, Some(AgentReported), "REPORTED"),
        (TimeLimit, None, "TIME LIMIT"),
        (Inconsistent, None, "INCONSISTENT"),
    ] {
        state.no_verify = trust == Some(AgentReported);
        state.termination = Some(Termination {
            reason,
            trust,
            elapsed_ms: 60_000,
            supporting_claims: vec![],
            detail: None,
        });
        let (frame, _) = screen(&app, &state, 100, 32);
        assert!(frame.contains(label), "{frame}");
        assert!(!frame.contains("proof accepted"), "{frame}");
        if reason != Optimal || state.no_verify {
            assert!(!frame.contains("SOLVED"), "{frame}");
        }
    }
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
        Event(Box<Event>),
        Primal(Lane, f64),
        Dual(f64),
    }
    let id = SessionId(uuid::Uuid::new_v4());
    let model_id = ModelId::of(b"fixture");
    let mut controller = Controller::new(
        id,
        ControllerConfig {
            no_baseline: false,
            no_verify: false,
            model_id,
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: Finite::try_from(1e-4).unwrap(),
            time_limit_ms: 600_000,
        },
    )
    .unwrap();
    let binding = |status| Event::BindingUpdated {
        binding: ModelBinding {
            revision: 2,
            status,
            snapshot: ArtifactId::of(b"source"),
            base_model_hash: None,
            module: "Demand".into(),
            declaration: "Demand.base".into(),
            detail: if status == BindingStatus::Passed {
                "PASS"
            } else {
                "checking"
            }
            .into(),
        },
    };
    let event = |e| Step::Event(Box::new(e));
    let steps = [
        (0, event(Event::SessionStarted)),
        (20, event(Event::LaneStarted { lane: Lane::Baseline })),
        (800, event(Event::LaneStarted { lane: Lane::Adaptive })),
        (2_000, Step::Dual(3_120.0)),
        (3_400, event(Event::AdaptiveModelSelected { model: "gpt-6.2-sol".into() })),
        (9_000, Step::Primal(Lane::Baseline, 5_210.0)),
        (31_000, Step::Primal(Lane::Baseline, 4_660.0)),
        (40_000, Step::Dual(3_640.0)),
        (74_000, Step::Primal(Lane::Baseline, 4_388.5)),
        (90_000, Step::Dual(3_870.0)),
        (96_000, Step::Primal(Lane::Adaptive, 4_102.0)),
        (141_000, Step::Primal(Lane::Adaptive, 4_015.25)),
        (150_000, Step::Dual(4_002.6)),
        (152_000, event(Event::BaselineStatusReported { native_status: "branch-and-bound · 3,812 nodes".into() })),
        (153_000, event(binding(BindingStatus::Checking))),
        (155_000, event(binding(BindingStatus::Passed))),
        (158_000, event(Event::TokenUsageUpdated { agent: AgentKind::Adaptive, usage: TokenUsage { input: 24_000, ..TokenUsage::default() } })),
        (160_000, event(Event::ObserverReport {
            text: app.lang.pick("Adaptive improved the incumbent to 4,015.25. The second binding matched the MPS. Adaptive is proving a lower bound in Lean.", "自适应求解将目标值改进到 4,015.25。第二次模型绑定通过。自适应求解正在用 Lean 证明下界。").into(),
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
                apply(&mut controller, ms, *event);
            }
            Step::Dual(value) => {
                let claim = Claim::DualBound {
                    value: Finite::try_from(value).unwrap(),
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
    app.feeds.transcript.message = app
        .lang
        .pick("Testing a tighter bound.", "正在尝试更强的下界。")
        .into();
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
        "Running HiGHS 1.16.1\nPresolving model\n  B&B tree  nodes 3812  gap 0.31%\n",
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
        for (width, height) in [
            (160, 45),
            (132, 28),
            (100, 32),
            (80, 24),
            (76, 24),
            (40, 12),
        ] {
            for view in View::ALL {
                app.select(view);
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

#[test]
fn import_marker_and_clipped_log_are_local_and_optional() -> anyhow::Result<()> {
    let args = crate::cli::Cli::try_parse_from(["rift", "fixture.mps", "--no-observer"])?;
    let config = Settings::default().resolve(args.solve)?;
    let temp = tempfile::tempdir()?;
    let paths = SessionPaths::create(temp.path(), SessionId(uuid::Uuid::new_v4()), false)?;
    let tools = paths.root.join("tools");
    std::fs::create_dir(&tools)?;
    let marker = tools.join("import-progress.json");
    let mut app = App::new(&paths, &config, Mode::Dark);
    app.lang = Lang::En;
    let (mut state, _) = scenario(&mut app);
    for (stage, label) in [("queued", "Queued"), ("building", "Building")] {
        std::fs::write(
            &marker,
            serde_json::to_vec(&serde_json::json!({"stage":stage,"module":"Mathlib.Data.Finset"}))?,
        )?;
        assert!(app.poll()?);
        assert!(!app.poll()?);
        let text = screen(&app, &state, 80, 24).0;
        assert!(
            text.contains(label)
                && text.contains("on the clock")
                && text.contains("Mathlib.Data.Finset"),
            "{text}"
        );
        app.select(View::Proof);
        let detail = screen(&app, &state, 160, 45).0;
        assert!(detail.contains("tools/imports.log"), "{detail}");
        app.select(View::Overview);
    }
    std::fs::write(marker, "{")?;
    assert!(app.poll()?);
    state.pending_verifications = 2;
    let text = screen(&app, &state, 80, 24).0;
    assert!(
        text.contains("checking candidates 2") && !text.contains("Mathlib.Data.Finset"),
        "{text}"
    );
    std::fs::write(paths.input.join("baseline.log"), vec![b'x'; 200_000])?;
    assert!(app.poll()?);
    assert!(screen(&app, &state, 40, 12).0.contains("Clipped · 5"));
    app.select(View::Proof);
    let detail = screen(&app, &state, 200, 45).0;
    assert!(detail.contains("input/baseline.log"), "{detail}");
    Ok(())
}
