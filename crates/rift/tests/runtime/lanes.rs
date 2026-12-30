use super::*;

#[test]
#[cfg_attr(
    target_os = "linux",
    ignore = "requires eight cores sharing L3 and a delegated cgroup"
)]
fn split_threads_reach_both_processes_and_the_run_manifest() {
    let fixture = Fixture::new();
    let result = checked(
        fixture
            .solve("split_threads", 10.0, true, "json")
            .args([
                "--baseline-threads",
                "2",
                "--adaptive-threads",
                "6",
                "--no-verify",
            ])
            .env("RIFT_TEST_CODEX_SCENARIO", "split_threads")
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(result.status, TerminationReason::Optimal);
    let root = fixture.root();
    assert_eq!(
        fs::read_to_string(root.join("baseline/threads-checked")).unwrap(),
        "2"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
    let resources = &manifest["resources"];
    assert_eq!(resources["baseline_threads"], 2);
    assert_eq!(resources["adaptive_threads"], 6);
    if cfg!(target_os = "linux") {
        assert_eq!(resources["enforcement"], "cgroup");
        assert_eq!(
            resources["lane_cgroups"]["session"]["cpu_max"],
            "800000 100000"
        );
    }
}

#[test]
fn worker_status_and_audited_bounds_control_the_terminal_decision() {
    for (scenario, expected, exit) in [
        ("infeasible", TerminationReason::Infeasible, 0),
        ("uncertain", TerminationReason::TimeLimit, 0),
        ("crash", TerminationReason::TimeLimit, 0),
        ("wide", TerminationReason::TimeLimit, 0),
        ("cross", TerminationReason::Inconsistent, 2),
        ("limit", TerminationReason::TimeLimit, 0),
    ] {
        let fixture = Fixture::new();
        let limit = if expected == TerminationReason::TimeLimit {
            0.7
        } else {
            5.0
        };
        let solved = checked(
            fixture
                .solve(scenario, limit, true, "json")
                .output()
                .unwrap(),
            exit,
        );
        assert_eq!(solved.status, expected, "{scenario}");
        if scenario == "crash" {
            assert_eq!(solved.baseline.status, LaneStatus::Failed);
        }
    }
}

#[test]
fn cancellation_reaps_the_worker_and_its_descendant() {
    let fixture = Fixture::new();
    let trace = fixture.temp.path().join("codex.trace");
    let mut child = fixture
        .solve("sleep", 15.0, true, "json")
        .env("RIFT_TEST_CODEX_SCENARIO", "await_stop")
        .env("RIFT_TEST_CODEX_TRACE", &trace)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let descendant = loop {
        let root = fs::read_dir(fixture.temp.path().join("runs"))
            .ok()
            .and_then(|mut children| children.next())
            .and_then(Result::ok);
        if let Some(root) = root
            && let Ok(pid) = fs::read_to_string(root.path().join("baseline/descendant.pid"))
            && let Ok(pid) = pid.parse::<i32>()
            && fs::read_to_string(root.path().join("adaptive/transcript.jsonl"))
                .is_ok_and(|text| text.contains("turn/started"))
        {
            break pid;
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("mock worker or Adaptive goal did not start");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    use rustix::process::{Pid, Signal, kill_process};
    assert_eq!(
        fs::read_to_string(fixture.root().join("input/model.mps")).unwrap(),
        MPS
    );
    kill_process(Pid::from_raw(child.id() as i32).unwrap(), Signal::INT).unwrap();
    let solved = checked(child.wait_with_output().unwrap(), 130);
    assert!(!fixture.root().join("input/model.mps").exists());
    assert_eq!(solved.status, TerminationReason::Cancelled);
    assert_eq!(
        solved.adaptive.native_exit.unwrap().kind,
        rift_core::event::LaneExitKind::Cancelled
    );
    let trace = fs::read_to_string(trace).unwrap();
    assert_eq!(trace.lines().filter(|l| *l == "thread/goal/set").count(), 2);
    assert!(trace.lines().any(|l| l == "turn/interrupt"));
    assert!(
        wait_for_exit(descendant),
        "descendant {descendant} survived cancellation"
    );
}

fn wait_for_exit(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let output = Command::new(Path::new("/bin/ps"))
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        if !output.status.success() || output.stdout.first() == Some(&b'Z') {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn adaptive_and_baseline_combine_verified_solution_and_global_bound() {
    let fixture = Fixture::new();
    let trace = fixture.temp.path().join("codex.trace");
    let result = checked(
        fixture
            .solve("bound_hold", 8.0, true, "json")
            .env("RIFT_TEST_CODEX_SCENARIO", "cooperate")
            .env("RIFT_TEST_CODEX_TRACE", &trace)
            .output()
            .unwrap(),
        0,
    );
    use rift_core::event::Lane;
    assert_eq!(result.status, TerminationReason::Optimal);
    assert_eq!(result.primal_source, Some(Lane::Adaptive));
    assert_eq!(result.dual_source, Some(Lane::Baseline));
    assert_eq!(result.statistics.adaptive_tokens, 34);
    let calls = fs::read_to_string(trace).unwrap();
    assert_eq!(calls.matches("thread/goal/set").count(), 2);
    assert!(calls.contains("turn/interrupt"));
    assert!(result.proof_finished_ms.is_none());
    assert!(!calls.contains("turn/start"));
    let transcript = fs::read_to_string(fixture.root().join("adaptive/transcript.jsonl")).unwrap();
    let starts: Vec<_> = transcript
        .lines()
        .filter_map(|line| {
            let event: serde_json::Value = serde_json::from_str(line).unwrap();
            (event["method"] == "turn/started")
                .then(|| event["params"]["turn"]["id"].as_str().unwrap().to_owned())
        })
        .collect();
    assert_eq!(starts, ["turn-1", "turn-2"]);
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.root().join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["adaptive"]["model"], "fixture-model");
}

#[test]
fn conflicting_adaptive_report_is_revoked_and_the_active_turn_is_steered() {
    let fixture = Fixture::new();
    let trace = fixture.temp.path().join("codex.trace");
    let result = checked(
        fixture
            .solve("incumbent_hold", 8.0, true, "json")
            .env("RIFT_TEST_CODEX_SCENARIO", "steer")
            .env("RIFT_TEST_CODEX_TRACE", &trace)
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(result.status, TerminationReason::TimeLimit);
    assert_eq!(
        result.dual_bound.map(|bound| bound.get()),
        Some(4.0),
        "{result:?}"
    );
    assert_eq!(result.statistics.conflicts, 1);
    assert_eq!(result.statistics.revoked_claims, 1);
    assert!(fs::read_to_string(trace).unwrap().contains("turn/steer"));
}

#[test]
fn blocked_goal_retries_once_and_only_progress_can_wake_it_again() {
    use rift_core::state::AgentGoalStatus;
    for (agent, worker, retries) in [
        ("blocked_again", "uncertain", 1),
        ("blocked_limited", "uncertain", 0),
        ("blocked_progress", "bound_hold", 2),
    ] {
        let fixture = Fixture::new();
        let trace = fixture.temp.path().join("codex.trace");
        let result = checked(
            fixture
                .solve(worker, 10.0, true, "json")
                .env("RIFT_TEST_CODEX_SCENARIO", agent)
                .env("RIFT_TEST_CODEX_TRACE", &trace)
                .output()
                .unwrap(),
            0,
        );
        let history = fs::read_to_string(fixture.root().join("events.jsonl")).unwrap();
        let trace = fs::read_to_string(trace).unwrap();
        let goal = result.adaptive.goal.as_ref().expect("blocked goal");
        assert_eq!(goal.resume_count, retries, "{agent} {result:?} {trace}");
        assert_eq!(goal.blocked_count, if retries == 0 { 1 } else { 2 });
        assert_eq!(
            trace.matches("thread/goal/get").count(),
            retries.max(1) as usize
        );
        assert_eq!(
            trace.matches("thread/goal/set").count(),
            2 + retries as usize
        );
        assert_eq!(trace.matches("turn/steer").count(), retries as usize);
        assert!(!trace.contains("turn/start"));
        assert_eq!(
            history.matches("\"type\":\"adaptive_blocked\"").count(),
            goal.blocked_count as usize
        );
        assert_eq!(
            history.matches("\"type\":\"adaptive_resumed\"").count(),
            retries as usize
        );
        if agent == "blocked_progress" {
            assert_eq!(goal.status, AgentGoalStatus::Active);
            assert_eq!(result.status, TerminationReason::Optimal);
            assert_eq!(result.statistics.conflicts, 1);
            assert_eq!(
                result.termination.trust,
                Some(rift_core::claim::TrustLevel::SolverReported)
            );
        } else {
            assert_eq!(goal.status, AgentGoalStatus::Blocked);
            assert!(goal.blocked_since_ms.is_some());
            assert_eq!(goal.last_error.is_some(), agent == "blocked_limited");
            assert_eq!(result.status, TerminationReason::Exhausted);
        }
    }
}

#[test]
fn controller_stops_adaptive_at_deadline_even_if_a_goal_turn_has_already_ended() {
    use rift_core::event::{Lane, LaneExitKind};

    for (scenario, expected_exit) in [
        ("completed", LaneExitKind::Cancelled),
        ("turn_failure", LaneExitKind::Failed),
        ("disconnect", LaneExitKind::Failed),
    ] {
        let fixture = Fixture::new();
        let trace = fixture.temp.path().join("codex.trace");
        let result = checked(
            fixture
                .solve("incumbent_hold", 4.0, true, "json")
                .env("RIFT_TEST_CODEX_SCENARIO", scenario)
                .env("RIFT_TEST_CODEX_TRACE", &trace)
                .output()
                .unwrap(),
            0,
        );
        assert_eq!(result.status, TerminationReason::TimeLimit, "{scenario}");
        assert_eq!(result.primal_source, Some(Lane::Baseline), "{scenario}");
        assert_eq!(result.adaptive.native_exit.unwrap().kind, expected_exit);
        let trace = fs::read_to_string(trace).unwrap();
        assert!(
            !trace.lines().any(|line| line == "turn/start"),
            "{scenario}"
        );
        assert!(
            trace.lines().any(|line| line == "thread/goal/set"),
            "{scenario}"
        );
        if scenario == "completed" {
            assert!(!trace.contains("thread/goal/get"));
            assert!(!trace.contains("turn/steer"));
            assert!(result.adaptive.goal.is_none());
            assert!(
                !fs::read_to_string(fixture.root().join("events.jsonl"))
                    .unwrap()
                    .contains("adaptive_blocked")
            );
            assert_eq!(
                trace
                    .lines()
                    .filter(|line| line.ends_with("thread/goal/set"))
                    .count(),
                2
            );
            assert!(!trace.contains("turn/interrupt"));
        }
    }
}

#[test]
fn adaptive_runs_without_solver_source_under_each_backend_policy() {
    for policy in ["open", "baseline-only", "all", "scip"] {
        let fixture = Fixture::new();
        let result = checked(
            fixture
                .solve("bound_hold", 8.0, true, "json")
                .args(["--agent-backends", policy])
                .env("RIFT_TEST_CODEX_SCENARIO", "cooperate")
                .output()
                .unwrap(),
            0,
        );
        assert_eq!(result.status, TerminationReason::Optimal, "{policy}");
        let root = fixture.root();
        assert!(!root.join("proof").exists());
        {
            let (agent, context) = ("adaptive", "context.md");
            let dir = root.join(agent);
            assert!(!dir.join("workspace/highs-source").exists());
            let context = fs::read_to_string(root.join("input").join(context)).unwrap();
            let environment = fs::read_to_string(dir.join("environment.json")).unwrap();
            for artifact in [&context, &environment] {
                for forbidden in ["highs_source", "c_cpp_source:", "highs-source"] {
                    assert!(
                        !artifact.contains(forbidden),
                        "{policy} {agent}: {forbidden}"
                    );
                }
            }
        }
        let status: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("input/status.json")).unwrap()).unwrap();
        assert!(status.get("remaining_seconds").is_none());
        assert!(status["snapshot"].get("remaining_ms").is_none());
        assert!(status["snapshot"].get("resources").is_none());
    }
}

#[test]
fn no_goal_cannot_terminate_a_live_worker() {
    let f = Fixture::new();
    let result = checked(
        f.solve("limit", 8., true, "json")
            .env("RIFT_TEST_CODEX_SCENARIO", "no_goal")
            .output()
            .unwrap(),
        0,
    );
    assert!(
        f.root()
            .join("adaptive/workspace/no-goal-rejected")
            .is_file()
    );
    assert_eq!(result.status, TerminationReason::TimeLimit);
    assert_eq!(result.proof_finished_ms, None);
    assert_eq!(result.proof.status, rift_core::proof::ProofStatus::Idle);
}

#[test]
fn highs_receives_only_improving_checked_artifacts_unless_disabled() {
    for mode in ["default", "flag", "config"] {
        let f = Fixture::new();
        fs::write(&f.model, MPS.replace("ENDATA", "BOUNDS\n LI b x 0\nENDATA")).unwrap();
        let mut command = f.solve("inject", 16.0, mode != "config", "json");
        command.env("RIFT_TEST_CODEX_SCENARIO", "inject");
        if mode == "flag" {
            command.arg("--no-inject-solutions");
        } else if mode == "config" {
            fs::write(
                f.temp.path().join("config.toml"),
                "[solver]\ninject_solutions = false\n",
            )
            .unwrap();
        }
        let solved = checked(command.output().unwrap(), 0);
        assert_eq!(
            solved.termination.trust,
            Some(rift_core::claim::TrustLevel::SolverReported),
            "{mode}"
        );
        assert_eq!(solved.primal_bound.unwrap().get(), 4.0);
        assert_eq!(solved.baseline.primal_bound.unwrap().get(), 8.0);
        let root = f.root();
        assert_eq!(root.join("baseline/injected").exists(), mode == "default");
        let config: toml::Table = fs::read_to_string(root.join("config.toml"))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            config["solver"]["inject_solutions"].as_bool(),
            Some(mode == "default")
        );
    }
}
