#![cfg(feature = "test-fixtures")]

use rift_core::{result::SolveResult, state::TerminationReason};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

const MPS: &str =
    "NAME Test\nROWS\n N objective\n G row\nCOLUMNS\n x objective 1 row 1\nRHS\n r row 4\nENDATA\n";

struct Fixture {
    temp: TempDir,
    model: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("input model.mps");
        fs::write(&model, MPS).unwrap();
        let highs_source = temp.path().join("highs-source");
        fs::create_dir(&highs_source).unwrap();
        fs::write(
            highs_source.join("Version.txt"),
            "HIGHS_MAJOR=1\nHIGHS_MINOR=15\nHIGHS_PATCH=1\n",
        )
        .unwrap();
        fs::write(
            highs_source.join("CMakeLists.txt"),
            "cmake_minimum_required(VERSION 3.15)\n",
        )
        .unwrap();
        symlink(
            env!("CARGO_BIN_EXE_rift-test-worker"),
            temp.path().join("rift-worker-highs"),
        )
        .unwrap();
        Self { temp, model }
    }

    fn rift(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rift"));
        command
            .env("RIFT_WORKER_DIR", self.temp.path())
            .env("RIFT_CODEX_PATH", env!("CARGO_BIN_EXE_rift-test-codex"))
            .env("RIFT_HIGHS_SOURCE", self.temp.path().join("highs-source"))
            .env("RIFT_DATA_DIR", self.temp.path())
            .env("RIFT_CONFIG_FILE", self.temp.path().join("config.toml"));
        command
    }

    fn solve(&self, scenario: &str, limit: f64, explicit: bool, format: &str) -> Command {
        let mut command = self.rift();
        if explicit {
            command.arg("solve");
        }
        command
            .arg(&self.model)
            .args([
                "--no-observer",
                "--resource-mode",
                "best-effort",
                "--no-tui",
                "--format",
                format,
                "--time-limit",
            ])
            .arg(limit.to_string())
            .env("RIFT_TEST_SCENARIO", scenario);
        command
    }

    fn root(&self) -> PathBuf {
        fs::read_dir(self.temp.path().join("runs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    }
}

fn checked(output: Output, exit_code: i32) -> SolveResult {
    assert_eq!(
        output.status.code(),
        Some(exit_code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&output.stdout)))
}

#[test]
fn solves_frozen_input_and_replays_the_same_verified_result() {
    let fixture = Fixture::new();
    let actual = fixture.temp.path().join("explicit-result.json");
    let solved = checked(
        fixture
            .solve("", 5.0, false, "json")
            .arg("--output")
            .arg(&actual)
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(solved.status, TerminationReason::Optimal);
    assert_eq!(solved.primal_bound.unwrap().get(), 4.0);
    assert_eq!(solved.dual_bound.unwrap().get(), 4.0);
    let root = fixture.root();
    let persisted: SolveResult = serde_json::from_slice(&fs::read(&actual).unwrap()).unwrap();
    assert_eq!(solved, persisted);
    assert_eq!(
        fs::read_to_string(root.join("input/model.mps")).unwrap(),
        MPS
    );
    assert_eq!(root.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(
        fs::read_to_string(root.join("input/baseline.log")).unwrap(),
        "test solver started\n"
    );
    let solution = root.join(solved.solution_artifact.as_ref().unwrap());
    let verified = fixture
        .rift()
        .arg("verify")
        .arg(&fixture.model)
        .arg(solution)
        .output()
        .unwrap();
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    let replayed = checked(
        fixture
            .rift()
            .args(["replay", "--json"])
            .arg(root)
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(solved, replayed);

    let manifest_path = fixture.root().join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(manifest["adaptive"]["network_policy"], "off");
    manifest["adaptive"]["network_policy"] = "packages-only".into();
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let replayed = checked(
        fixture
            .rift()
            .args(["replay", "--json"])
            .arg(fixture.root())
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(solved, replayed);
}

#[test]
fn replay_detects_an_altered_claim_disposition() {
    let fixture = Fixture::new();
    checked(fixture.solve("", 5.0, true, "json").output().unwrap(), 0);
    let root = fixture.root();
    let path = root.join("events.jsonl");
    let original = fs::read_to_string(&path).unwrap();
    let altered = original.replacen(
        "\"disposition\":\"accepted\"",
        "\"disposition\":\"revoked\"",
        1,
    );
    assert_ne!(original, altered);
    fs::write(path, altered).unwrap();
    let output = fixture.rift().arg("replay").arg(root).output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("journal effects diverge"));
}

#[test]
fn benchmark_counts_conclusion_provenance_from_committed_journals() {
    let solver_reported = Fixture::new();
    let agent_reported = Fixture::new();
    let inconsistent = Fixture::new();
    for (fixture, worker, codex, status, exit) in [
        (
            &solver_reported,
            "bound_hold",
            "cooperate",
            TerminationReason::Optimal,
            0,
        ),
        (
            &agent_reported,
            "incumbent_hold",
            "steer",
            TerminationReason::Optimal,
            0,
        ),
        (
            &inconsistent,
            "cross",
            "",
            TerminationReason::Inconsistent,
            2,
        ),
    ] {
        let result = checked(
            fixture
                .solve(worker, 8.0, true, "json")
                .env("RIFT_TEST_CODEX_SCENARIO", codex)
                .output()
                .unwrap(),
            exit,
        );
        assert_eq!(result.status, status);
    }
    let roots = [
        solver_reported.root(),
        agent_reported.root(),
        inconsistent.root(),
    ];
    fs::write(roots[0].join("result.json"), "{}").unwrap();
    let output = solver_reported
        .rift()
        .args(["benchmark", "summarize"])
        .args(&roots)
        .env_remove("RIFT_CODEX_PATH")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::json!({
            "schema_version": 1,
            "sessions": 3,
            "conclusions": {
                "agent_reported": 1,
                "solver_reported": 1,
                "independently_verified": 0,
                "without_mathematical_conclusion": 1,
            }
        })
    );
    let duplicate = solver_reported
        .rift()
        .args(["benchmark", "summarize"])
        .args([&roots[0], &roots[0]])
        .output()
        .unwrap();
    assert!(!duplicate.status.success());
    assert!(duplicate.stdout.is_empty());
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("duplicate benchmark session"));
}

#[test]
fn worker_status_and_audited_bounds_control_the_terminal_decision() {
    for (scenario, expected, exit) in [
        ("infeasible", TerminationReason::Infeasible, 0),
        ("uncertain", TerminationReason::Exhausted, 0),
        ("crash", TerminationReason::Exhausted, 0),
        ("wide", TerminationReason::Exhausted, 0),
        ("cross", TerminationReason::Inconsistent, 2),
        ("limit", TerminationReason::TimeLimit, 0),
    ] {
        let fixture = Fixture::new();
        let limit = if scenario == "limit" { 0.7 } else { 5.0 };
        let solved = checked(
            fixture
                .solve(scenario, limit, true, "json")
                .output()
                .unwrap(),
            exit,
        );
        assert_eq!(solved.status, expected, "{scenario}");
    }
}

#[test]
fn jsonl_contains_only_events_and_finishes_with_persisted_result() {
    let fixture = Fixture::new();
    let solved = fixture.solve("", 5.0, true, "jsonl").output().unwrap();
    assert!(
        solved.status.success(),
        "{}",
        String::from_utf8_lossy(&solved.stderr)
    );
    let events: Vec<serde_json::Value> = String::from_utf8(solved.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.first().unwrap()["type"], "session_started");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "solution_verified")
    );
    assert!(events.iter().any(|event| {
        event["type"] == "primal_accepted"
            && event["trust"] == "verified"
            && event["value"].as_f64() == Some(4.0)
    }));
    assert!(events.iter().any(|event| {
        event["type"] == "dual_accepted"
            && event["lane"] == "baseline"
            && event["trust"] == "solver_reported"
    }));
    assert_eq!(events.last().unwrap()["type"], "session_finished");
    assert_eq!(events.last().unwrap()["status"], "optimal");
    assert!(fixture.root().join("result.json").is_file());
}

#[test]
fn an_unread_jsonl_pipe_does_not_prevent_persisting_the_result() {
    let fixture = Fixture::new();
    let mut child = fixture
        .solve("many_bounds", 2.0, true, "jsonl")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("unread JSONL pipe held up finalization");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    let root = fixture.root();
    let saved: SolveResult =
        serde_json::from_slice(&fs::read(root.join("result.json")).unwrap()).unwrap();
    let replayed = checked(
        fixture
            .rift()
            .arg("replay")
            .arg(root)
            .arg("--json")
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(saved, replayed);
    assert!(saved.statistics.accepted_dual_bounds > 100);
}

#[test]
fn configuration_file_is_overridden_by_explicit_flags() {
    let fixture = Fixture::new();
    fs::write(
        fixture.temp.path().join("config.toml"),
        "[solver]\nbackend = \"copt\"\ntrust_agent = false\n",
    )
    .unwrap();
    let solved = checked(
        fixture
            .solve("", 5.0, true, "json")
            .args(["--backend", "highs", "--trust-agent"])
            .output()
            .unwrap(),
        0,
    );
    assert!(solved.trust_agent);
    assert_eq!(solved.baseline.backend.as_deref(), Some("highs"));
}

#[test]
fn cancellation_reaps_the_worker_and_its_descendant() {
    let fixture = Fixture::new();
    let mut child = fixture
        .solve("sleep", 15.0, true, "json")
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
        {
            break pid;
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("mock worker did not start its descendant");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    use rustix::process::{Pid, Signal, kill_process};
    kill_process(Pid::from_raw(child.id() as i32).unwrap(), Signal::INT).unwrap();
    let solved = checked(child.wait_with_output().unwrap(), 130);
    assert_eq!(solved.status, TerminationReason::Cancelled);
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
    assert!(
        fs::read_to_string(trace)
            .unwrap()
            .contains("turn/interrupt")
    );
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
    assert_eq!(result.status, TerminationReason::Optimal);
    assert_eq!(result.statistics.conflicts, 1);
    assert_eq!(result.statistics.revoked_claims, 1);
    assert!(fs::read_to_string(trace).unwrap().contains("turn/steer"));
}

#[test]
fn adaptive_exits_after_its_only_turn_while_baseline_keeps_solving() {
    use rift_core::event::{Lane, LaneExitKind};

    for (scenario, expected_exit) in [
        ("completed", LaneExitKind::Completed),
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
        assert_eq!(
            trace.lines().filter(|line| *line == "turn/start").count(),
            1,
            "{scenario}"
        );
    }
}

#[test]
fn headless_solve_with_no_credentials_stops_in_preflight() {
    let fixture = Fixture::new();
    let output = fixture
        .solve("", 5.0, false, "json")
        .env("RIFT_TEST_CODEX_SCENARIO", "unauthenticated")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("AUTH_REQUIRED"));
    assert!(!fixture.temp.path().join("runs").exists());
}

#[test]
fn disk_budget_ends_a_session_and_records_resource_usage() {
    let fixture = Fixture::new();
    let output = fixture
        .solve("limit", 8.0, true, "json")
        .args(["--disk-limit-mib", "1"])
        .output()
        .unwrap();
    let result = checked(output, 0);
    assert_eq!(result.status, TerminationReason::ResourceLimit);
    assert!(result.termination.detail.unwrap().contains("disk bytes"));
}

#[test]
fn observer_starts_at_seven_seconds_and_reports_without_forming_claims() {
    let fixture = Fixture::new();
    let output = fixture
        .rift()
        .arg("solve")
        .arg(&fixture.model)
        .args([
            "--no-tui",
            "--format",
            "jsonl",
            "--time-limit",
            "9",
            "--resource-mode",
            "best-effort",
        ])
        .env("RIFT_TEST_SCENARIO", "limit")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let started = events
        .iter()
        .find(|event| event["type"] == "observer_started")
        .unwrap();
    assert!((7_000..8_100).contains(&started["elapsed_ms"].as_u64().unwrap()));
    let report = events
        .iter()
        .find(|event| event["type"] == "observer_report")
        .unwrap();
    assert_eq!(report["source"], "observer");
    assert_eq!(report["text"], "Observed solver progress.");
    assert!(!events.iter().any(|event| event["type"] == "claim_received"));
    let finished = events.last().unwrap();
    assert_eq!(finished["result"]["statistics"]["observer_tokens"], 13);
    assert_eq!(finished["status"], "time_limit");
}

#[test]
fn observer_failure_uses_deterministic_reports_and_preserves_solver_progress() {
    let fixture = Fixture::new();
    fs::write(
        fixture.temp.path().join("config.toml"),
        "[observer]\nstart_delay_seconds=0\n",
    )
    .unwrap();
    let output = fixture
        .rift()
        .arg("solve")
        .arg(&fixture.model)
        .args([
            "--no-tui",
            "--format",
            "jsonl",
            "--time-limit",
            "1.5",
            "--resource-mode",
            "best-effort",
        ])
        .env("RIFT_TEST_SCENARIO", "bound_hold")
        .env("RIFT_TEST_CODEX_SCENARIO", "observer_error")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "observer_report"
                && event["source"] == "controller_summary")
    );
    assert_eq!(events.last().unwrap()["result"]["dual_bound"], 4.0);
    assert_eq!(events.last().unwrap()["status"], "time_limit");
}

#[test]
fn highs_source_is_writable_in_workspace_when_allowed_and_omitted_when_disallowed() {
    let fixture = Fixture::new();
    let result = checked(
        fixture
            .solve("bound_hold", 8.0, true, "json")
            .env("RIFT_TEST_CODEX_SCENARIO", "cooperate")
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(result.status, TerminationReason::Optimal);
    let root = fixture.root();
    let copied_cmake = root.join("adaptive/workspace/highs-source/CMakeLists.txt");
    assert!(copied_cmake.is_file());
    assert_ne!(
        fs::metadata(&copied_cmake).unwrap().permissions().mode() & 0o200,
        0,
        "workspace highs-source must be writable"
    );
    let status_json: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("input/status.json")).unwrap()).unwrap();
    assert!(status_json.get("remaining_seconds").is_none());
    assert!(status_json["snapshot"].get("remaining_ms").is_none());
    assert!(status_json["snapshot"].get("resources").is_none());

    // When highs is disallowed by backend policy, missing RIFT_HIGHS_SOURCE does not error
    // and workspace/highs-source is not created.
    let research = Fixture::new();
    let scip_result = checked(
        research
            .solve("bound_hold", 5.0, true, "json")
            .args(["--agent-backends", "scip"])
            .env("RIFT_TEST_CODEX_SCENARIO", "cooperate")
            .env_remove("RIFT_HIGHS_SOURCE")
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(scip_result.status, TerminationReason::Optimal);
    assert!(
        !research
            .root()
            .join("adaptive/workspace/highs-source")
            .exists()
    );

    // When highs is allowed and source is missing, adaptive environment fails directly.
    let missing = Fixture::new();
    let missing_result = checked(
        missing
            .solve("incumbent_hold", 3.0, true, "json")
            .env_remove("RIFT_HIGHS_SOURCE")
            .output()
            .unwrap(),
        0,
    );
    let adaptive_exit = missing_result.adaptive.native_exit.unwrap();
    assert_eq!(adaptive_exit.kind, rift_core::event::LaneExitKind::Failed);
    assert!(
        adaptive_exit
            .detail
            .unwrap()
            .contains("HiGHS source is unavailable")
    );
}

#[test]
fn observer_skips_silent_turns_without_falling_back_to_controller_summary() {
    let fixture = Fixture::new();
    fs::write(
        fixture.temp.path().join("config.toml"),
        "[observer]\nstart_delay_seconds=0\n",
    )
    .unwrap();
    let output = fixture
        .rift()
        .arg("solve")
        .arg(&fixture.model)
        .args([
            "--no-tui",
            "--format",
            "jsonl",
            "--time-limit",
            "1.5",
            "--resource-mode",
            "best-effort",
        ])
        .env("RIFT_TEST_SCENARIO", "bound_hold")
        .env("RIFT_TEST_CODEX_SCENARIO", "observer_silent")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "observer_started")
    );
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "observer_report")
    );
}
