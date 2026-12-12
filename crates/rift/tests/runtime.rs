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
            "HIGHS_MAJOR=1\nHIGHS_MINOR=16\nHIGHS_PATCH=0\n",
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
            .env("RIFT_TEST_FIXTURES", "1")
            .env(
                "RIFT_TEST_HIGHS_SOURCE",
                self.temp.path().join("highs-source"),
            )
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

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the pinned Lean project, built Mathlib imports, and Bubblewrap"]
fn strict_proof_survives_adaptive_exit_and_updates_the_bound() {
    let fixture = Fixture::new();
    let project = std::env::var_os("RIFT_TEST_PROOF_PROJECT").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../proof-lean"),
        PathBuf::from,
    );
    let output = fixture
        .solve("proof", 45.0, true, "json")
        .args([
            "--proof-mode",
            "strict",
            "--proof-task-seconds",
            "35",
            "--proof-project",
        ])
        .arg(project)
        .env("RIFT_TEST_CODEX_SCENARIO", "proof")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let result = checked(output, 0);
    assert_eq!(result.status, TerminationReason::Exhausted, "{stderr}");

    let root = fixture.root();
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let journal: Vec<serde_json::Value> = events
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let event = |name: &str| {
        journal
            .iter()
            .position(|entry| entry["type"] == name)
            .unwrap_or_else(|| panic!("missing {name}\n{stderr}\n{events}"))
    };
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(root.join("adaptive/workspace/proof-receipt.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["proof_status"], "pending");
    assert_eq!(receipt["accepted"], false);

    let claim = journal
        .iter()
        .position(|entry| entry["type"] == "claim_received" && entry["lane"] == "adaptive")
        .expect("Adaptive claim must be journaled");
    let created = journal[claim]["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|effect| effect["type"] == "create_proof_task")
        .unwrap();
    let task_id = created["binding"]["task_id"].as_str().unwrap();
    assert_eq!(created["binding"]["claim_id"], receipt["claim_id"]);
    assert_eq!(created["binding"]["canonical_bound"], 3.0);

    let started = event("proof_agent_started");
    let archived = event("proof_candidate_archived");
    let finished = event("proof_finished");
    let finalized = event("finalization_completed");
    assert!(claim < started && started < archived && archived < finished && finished < finalized);
    assert!(
        journal[..finished]
            .iter()
            .any(|entry| entry["type"] == "lane_exited" && entry["lane"] == "adaptive")
    );
    assert_eq!(journal[started]["task_id"], task_id);
    assert_eq!(journal[archived]["task_id"], task_id);
    assert_eq!(journal[finished]["result"]["task_id"], task_id);
    assert_eq!(
        journal[finished]["result"]["status"], "verified",
        "{stderr}\n{events}"
    );
    assert_eq!(
        journal[finished]["result"]["proof_hash"],
        journal[archived]["proof_hash"]
    );
    assert_eq!(result.dual_bound.unwrap().get(), 3.0);
    assert_eq!(
        result.dual_trust,
        Some(rift_core::claim::TrustLevel::LeanVerified)
    );

    let proof = root.join("proof");
    let task = proof.join("tasks").join(task_id);
    for filename in [
        "task.json",
        "RIFTTarget.lean",
        "exact-model.json",
        "Candidate.lean",
        "result.json",
    ] {
        assert!(task.join(filename).is_file(), "missing archived {filename}");
    }
    let transcript = fs::read_to_string(proof.join("transcript.jsonl")).unwrap();
    assert!(transcript.contains("Read Adaptive evidence and wrote candidate."));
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
        event["type"] == "solution_verified" && event["result"]["status"] == "accepted"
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
    assert_eq!(result.primal_source, Some(Lane::Adaptive));
    assert_eq!(result.dual_source, Some(Lane::Baseline));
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
fn agent_unbounded_report_archives_evidence_and_supports_the_result() {
    use rift_core::{ArtifactId, claim::TrustLevel};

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
    assert_eq!(result.status, TerminationReason::Unbounded);
    assert_eq!(result.termination.trust, Some(TrustLevel::AgentReported));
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
    assert_eq!(result.status, TerminationReason::Optimal);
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

    // The SCIP-only session does not use or require the HiGHS source.
    let research = Fixture::new();
    let scip_result = checked(
        research
            .solve("bound_hold", 5.0, true, "json")
            .args(["--agent-backends", "scip"])
            .env("RIFT_TEST_CODEX_SCENARIO", "cooperate")
            .env_remove("RIFT_TEST_HIGHS_SOURCE")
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
            .env_remove("RIFT_TEST_HIGHS_SOURCE")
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
