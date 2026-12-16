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
            .env("RIFT_TEST_FIXTURES", "1")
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
fn solves_frozen_input_and_persists_the_verified_result_and_events() {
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
    assert_eq!(
        solved.solution_artifact.as_deref(),
        Some("artifacts/solutions/best.sol")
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
    let saved: SolveResult =
        serde_json::from_slice(&fs::read(root.join("result.json")).unwrap()).unwrap();
    assert_eq!(solved, saved);
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let events: Vec<serde_json::Value> = events
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.first().unwrap()["type"], "session_started");
    assert!(events.iter().any(|event| {
        event["type"] == "solution_verified"
            && event["result"]["status"] == "checked"
            && event["result"]["strict"] == true
    }));
    assert_eq!(events.last().unwrap()["type"], "finalization_completed");

    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["adaptive"]["network_policy"], "off");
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
            && event["trust"] == "miplib_verified"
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
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(events.lines().last().unwrap()).unwrap();
    assert_eq!(last["type"], "finalization_completed");
    assert!(saved.statistics.accepted_dual_bounds > 100);
}

#[test]
fn configuration_file_is_overridden_by_explicit_flags() {
    let fixture = Fixture::new();
    fs::write(
        fixture.temp.path().join("config.toml"),
        "[solver]\nbackend = \"copt\"\n",
    )
    .unwrap();
    let solved = checked(
        fixture
            .solve("", 5.0, true, "json")
            .args(["--backend", "highs"])
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(solved.baseline.backend.as_deref(), Some("highs"));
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
    kill_process(Pid::from_raw(child.id() as i32).unwrap(), Signal::INT).unwrap();
    let solved = checked(child.wait_with_output().unwrap(), 130);
    assert_eq!(solved.status, TerminationReason::Cancelled);
    assert_eq!(
        solved.adaptive.native_exit.unwrap().kind,
        rift_core::event::LaneExitKind::Cancelled
    );
    assert!(
        fs::read_to_string(trace)
            .unwrap()
            .contains("thread/goal/set\nthread/goal/set\nturn/interrupt")
    );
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
    assert_eq!(result.primal_source, Some(Lane::Adaptive.into()));
    assert_eq!(result.dual_source, Some(Lane::Baseline.into()));
    assert_eq!(result.statistics.adaptive_tokens, 34);
    let calls = fs::read_to_string(trace).unwrap();
    assert!(calls.contains("thread/goal/set\nthread/goal/set\nturn/interrupt"));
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
fn agent_report_cli_requires_nonempty_evidence_and_omits_optimal() {
    let fixture = Fixture::new();
    let empty = fixture.temp.path().join("empty.txt");
    fs::write(&empty, b"").unwrap();
    for args in [
        &["bound", "--value", "4"][..],
        &["infeasible"],
        &["unbounded"],
    ] {
        let missing = fixture.rift().arg("report").args(args).output().unwrap();
        assert_eq!(missing.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&missing.stderr).contains("--evidence"));
        let empty = fixture
            .rift()
            .arg("report")
            .args(args)
            .arg("--evidence")
            .arg(&empty)
            .output()
            .unwrap();
        assert_eq!(empty.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&empty.stderr).contains("artifact file is empty"));
    }
    let removed = fixture.rift().args(["report", "optimal"]).output().unwrap();
    assert_eq!(removed.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&removed.stderr).contains("unrecognized subcommand 'optimal'"));
}

#[test]
fn agent_unbounded_report_archives_evidence_without_stopping() {
    use rift_core::ArtifactId;

    let fixture = Fixture::new();
    fs::write(
        &fixture.model,
        MPS.replace("x objective 1 row 1", "x objective -1 row 1"),
    )
    .unwrap();
    let result = checked(
        fixture
            .solve("limit", 8.0, true, "json")
            .env("RIFT_TEST_CODEX_SCENARIO", "unbounded")
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(result.status, TerminationReason::TimeLimit);
    assert_eq!(result.termination.trust, None);
    let evidence = b"x = 4 + t, t >= 0; objective = -4 - t\n";
    let id = ArtifactId::of(evidence).to_string();
    let root = fixture.root();
    assert_eq!(
        fs::read(root.join("artifacts/evidence").join(&id)).unwrap(),
        evidence
    );
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    assert!(events.lines().any(|line| {
        let event: serde_json::Value = serde_json::from_str(line).unwrap();
        event["type"] == "claim_received"
            && event["claim"]["type"] == "unbounded"
            && event["claim"]["evidence"] == id
    }));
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
    assert!(result.dual_bound.is_none());
    assert_eq!(result.statistics.conflicts, 1);
    assert_eq!(result.statistics.revoked_claims, 1);
    assert!(fs::read_to_string(trace).unwrap().contains("turn/steer"));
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
        assert_eq!(
            result.primal_source,
            Some(Lane::Baseline.into()),
            "{scenario}"
        );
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
            assert_eq!(
                trace
                    .lines()
                    .filter(|line| *line == "thread/goal/set")
                    .count(),
                2
            );
            assert!(!trace.contains("turn/interrupt"));
        }
    }
}

#[test]
fn login_short_circuits_when_already_authenticated() {
    for options in [&[][..], &["--device-auth"][..], &["--with-api-key"][..]] {
        let fixture = Fixture::new();
        let trace = fixture.temp.path().join("codex.trace");
        let output = fixture
            .rift()
            .arg("login")
            .args(options)
            .env_remove("OPENAI_API_KEY")
            .env("RIFT_TEST_CODEX_TRACE", &trace)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"Already logged in to Codex.\n");
        assert_eq!(fs::read_to_string(trace).unwrap(), "login status\n");
    }
}

#[test]
fn login_starts_the_requested_flow_when_signed_out() {
    let fixture = Fixture::new();
    let trace = fixture.temp.path().join("codex.trace");
    let output = fixture
        .rift()
        .args(["login", "--device-auth"])
        .env("RIFT_TEST_CODEX_SCENARIO", "unauthenticated")
        .env("RIFT_TEST_CODEX_TRACE", &trace)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(trace).unwrap(),
        "login status\nlogin --device-auth\n"
    );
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
fn observer_starts_at_seven_seconds_and_reports_without_forming_claims() {
    let fixture = Fixture::new();
    let output = fixture
        .rift()
        .arg("solve")
        .arg(&fixture.model)
        .args(["--no-tui", "--format", "jsonl", "--time-limit", "9"])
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
        .args(["--no-tui", "--format", "jsonl", "--time-limit", "1.5"])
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
        .args(["--no-tui", "--format", "jsonl", "--time-limit", "1.5"])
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

#[test]
#[ignore = "requires rift setup and RIFT_VERIFT_HOME"]
fn managed_verify_auto_closes_and_replays() {
    formal_submission(false);
}

#[test]
#[ignore = "requires rift setup and RIFT_VERIFT_HOME"]
fn managed_cli_pauses_and_resumes_same_verification() {
    formal_submission(true);
}

/// Run with real VERIFT and no remote agent. Supply model.mps.gz, best.sol
/// and exported case/ and proof/ trees. No scripts or receipts are imported.
#[test]
#[ignore = "requires installed VERIFT and RIFT_TEST_SNOWY_BUNDLE"]
fn independent_snowy_proof_and_replay() {
    let bundle = PathBuf::from(std::env::var_os("RIFT_TEST_SNOWY_BUNDLE").unwrap());
    let mut fixture = Fixture::new();
    fixture.model = bundle.join("model.mps.gz");
    let deps = rift_core::dependencies::root()
        .unwrap()
        .canonicalize()
        .unwrap();
    symlink(
        deps.parent().unwrap(),
        fixture.temp.path().join("dependencies"),
    )
    .unwrap();
    let output = fixture
        .solve("uncertain", 300., true, "json")
        .env("RIFT_TEST_CODEX_SCENARIO", "independent")
        .env("RIFT_TEST_SUBMISSION", &bundle)
        .output()
        .unwrap();
    let root = fixture.root();
    let journal = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let solved = checked(output, 0);
    assert_eq!(
        solved.status,
        TerminationReason::Optimal,
        "{}",
        journal.lines().rev().take(6).collect::<Vec<_>>().join("\n")
    );
    assert_eq!(solved.termination.basis, rift_core::proof::Basis::Verift);
    let case: serde_json::Value =
        serde_json::from_slice(&fs::read(bundle.join("case/case.json")).unwrap()).unwrap();
    assert_eq!(
        solved.exact.dual.as_deref(),
        case["claim"]["bound"].as_str()
    );
    assert_eq!(journal.matches("\"proof_checked\"").count(), 1);
    let evidence = solved.proof.evidence.as_ref().unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join(&evidence.receipt)).unwrap()).unwrap();
    let metrics = &report["metrics"];
    let elapsed = |name: &str| metrics[name].as_u64().unwrap() as f64 / 1e6;
    let offered = journal
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|event| event["type"] == "proof_offered")
        .unwrap();
    let start = offered["elapsed_ms"].as_u64().unwrap() as f64 / 1000.;
    eprintln!(
        "Verification to decision {:.3}s, reuse {}, stages {}, parallel {}, Lean {:.3}s, Native {:.3}s, checks {:.3}s",
        solved.elapsed_seconds - start,
        report["reuse"],
        report["validation"]["stages"],
        metrics["parallel"],
        elapsed("proof_us"),
        elapsed("native_us"),
        elapsed("checks_us")
    );
    if metrics["parallel"] == true {
        assert!(elapsed("checks_us") < elapsed("proof_us") + elapsed("native_us"));
        assert_eq!(report["cache_hit"], false);
    }
    assert_eq!(solved.exact.primal, solved.exact.dual);
    assert!(solved.adaptive.dual_bound.is_none());
    assert!(journal.contains("\"proof_offered\"") && !journal.contains("\"proof_goal_issued\""));
    eprintln!(
        "Formal check in {:.3}s, {:?}, {:?}, gap {:?}",
        solved.elapsed_seconds, solved.status, solved.exact.dual, solved.exact.gap
    );
    let out = fixture
        .rift()
        .arg("replay")
        .arg(root.join("review"))
        .arg("--model")
        .arg(&fixture.model)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    eprintln!("{}", String::from_utf8_lossy(&out.stdout));
}

fn formal_submission(concurrent: bool) {
    let fixture = Fixture::new();
    let home = PathBuf::from(std::env::var_os("RIFT_VERIFT_HOME").unwrap());
    let deps = rift_core::dependencies::root()
        .unwrap()
        .canonicalize()
        .unwrap();
    symlink(
        deps.parent().unwrap(),
        fixture.temp.path().join("dependencies"),
    )
    .unwrap();
    fs::write(
        &fixture.model,
        include_bytes!("../../../examples/first.mps"),
    )
    .unwrap();
    let draft = fixture.temp.path().join("draft");
    let prep = Command::new(home.join(".venv/bin/python"))
        .args([
            "-I",
            "-B",
            "-c",
            include_str!("../../../prompts/prepare.py"),
        ])
        .arg(&draft)
        .args(["--lp", "--bound", "4"])
        .env("RIFT_SOURCE", &fixture.model)
        .output()
        .unwrap();
    assert!(
        prep.status.success(),
        "{}",
        String::from_utf8_lossy(&prep.stderr)
    );
    fs::write(
        fixture.temp.path().join("config.toml"),
        "[observer]
start_delay_seconds=0
min_interval_seconds=1
max_interval_seconds=360
",
    )
    .unwrap();
    let output = fixture
        .rift()
        .arg("solve")
        .arg(&fixture.model)
        .args([
            "--no-tui",
            "--format",
            "json",
            "--time-limit",
            "360",
            "--language",
            if concurrent { "zh" } else { "en" },
        ])
        .env("RIFT_TEST_SCENARIO", "uncertain")
        .env("RIFT_TEST_CODEX_SCENARIO", "formal")
        .env("RIFT_TEST_SUBMISSION", &draft)
        .env("RIFT_TEST_CONTROL", if concurrent { "1" } else { "0" })
        .output()
        .unwrap();
    let root = fixture.root();
    let details = || {
        [
            "adaptive/stderr.log",
            "proof-agent/stderr.log",
            "events.jsonl",
        ]
        .map(|file| fs::read_to_string(root.join(file)).unwrap_or_default())
    };
    assert!(
        output.status.success(),
        "{} {:?}",
        String::from_utf8_lossy(&output.stderr),
        details()
    );
    let solved = checked(output, 0);
    assert_eq!(
        solved.termination.basis,
        rift_core::proof::Basis::Verift,
        "{:?}",
        details()
    );
    assert_eq!(solved.status, TerminationReason::Optimal);
    assert_eq!(solved.exact.dual.as_deref(), Some("4"));
    let deps = &solved.proof.evidence.as_ref().unwrap().dependencies;
    assert_eq!(deps["theorem_hit"], false);
    let journal = fs::read_to_string(root.join("events.jsonl")).unwrap();
    assert_eq!(journal.matches("\"type\":\"proof_offered\"").count(), 1);
    assert_eq!(journal.matches("\"type\":\"proof_checked\"").count(), 1);
    assert!(!journal.contains("proof_submitted"));
    assert_eq!(fs::read_dir(root.join("proof")).unwrap().count(), 1);
    if concurrent {
        let id = solved.proof.evidence.unwrap().attempt.id;
        let trace = fs::read_to_string(root.join("proof").join(id).join("verift.err")).unwrap();
        let (_, resumed) = trace
            .split_once("stage paused")
            .expect("pause acknowledged");
        assert!(resumed.contains("stage resumed"));
        return;
    }
    let reports = fs::read_to_string(root.join("observer/reports.jsonl")).unwrap();
    assert!(
        reports.contains("VERIFT verification after Adaptive finished."),
        "{reports}"
    );
    assert!(reports.contains("passed VERIFT (KERNEL)"), "{reports}");
    let review = root.join("review");
    assert!(!review.join("proof-agent").exists());
    assert!(
        !fs::read_to_string(review.join("events.jsonl"))
            .unwrap()
            .contains("VERIFT verification")
    );
    let replay = |run: &Path| {
        fixture
            .rift()
            .arg("replay")
            .arg(run)
            .arg("--model")
            .arg(&fixture.model)
            .output()
            .unwrap()
    };
    for run in [&root, &review] {
        let out = replay(run);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let receipt = review.join(&solved.proof.evidence.unwrap().receipt);
    fs::remove_file(&receipt).unwrap();
    fs::write(receipt, br#"{"status":"accepted"}"#).unwrap();
    assert!(!replay(&review).status.success());
}
