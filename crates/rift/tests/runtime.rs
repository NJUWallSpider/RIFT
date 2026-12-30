#![cfg(feature = "test-fixtures")]

use rift_core::{
    result::SolveResult,
    state::{LaneStatus, TerminationReason},
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

#[path = "runtime/export.rs"]
mod export;
#[path = "runtime/history.rs"]
mod history;
#[path = "runtime/language.rs"]
mod language;
#[path = "runtime/preflight.rs"]
mod preflight;
#[path = "runtime/solo.rs"]
mod solo;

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

    fn with_lean() -> Self {
        let f = Self::new();
        let packages = PathBuf::from(std::env::var_os("RIFT_MATHLIB_PACKAGES").unwrap());
        let project = packages.parent().unwrap().parent().unwrap();
        fs::create_dir(f.temp.path().join("lean")).unwrap();
        symlink(project, f.temp.path().join("lean/4.36.0")).unwrap();
        f
    }

    fn rift(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rift"));
        // Keep native SDK overrides out of the deliberately unversioned
        // worker fixture. The native integration suite exercises real SDKs.
        for backend in ["highs", "scip", "gurobi", "copt"] {
            command.env_remove(rift_core::dependencies::library_override(backend));
        }
        command
            .env("LC_ALL", "C")
            .env("RIFT_WORKER_DIR", self.temp.path())
            .env("RIFT_CODEX_PATH", env!("CARGO_BIN_EXE_rift-test-codex"))
            .env("RIFT_TEST_FIXTURES", "1")
            .env_remove("RIFT_LEAN_PREFIX")
            .env("RIFT_DATA_DIR", self.temp.path())
            .env("RIFT_CONFIG_FILE", self.temp.path().join("config.toml"));
        command
    }

    fn solve(&self, scenario: &str, limit: f64, explicit: bool, format: &str) -> Command {
        let mut command = self.rift();
        if explicit {
            command.arg("solve");
        }
        if matches!(scenario, "" | "infeasible") {
            command.env("RIFT_TEST_CODEX_SCENARIO", "await_stop");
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
    let result: SolveResult = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&output.stdout)));
    result.validate_evidence(None).unwrap();
    result
}

#[test]
fn start_uses_the_requested_file_and_finishes_through_the_normal_controller() {
    let f = Fixture::new();
    let result = f
        .rift()
        .arg("start")
        .arg("--keep-input")
        .arg(&f.model)
        .args(["--no-tui", "--time-limit", "5"])
        .env("RIFT_TEST_CODEX_SCENARIO", "await_stop")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{:?}",
        String::from_utf8_lossy(&result.stderr)
    );
    let summary = String::from_utf8(result.stdout).unwrap();
    assert!(
        summary.contains("Primal 4") && summary.contains("solver_reported"),
        "{summary}"
    );
    let run = f.root();
    assert_eq!(
        fs::read(run.join("input/model.mps")).unwrap(),
        fs::read(f.model).unwrap()
    );
    let saved: SolveResult =
        serde_json::from_slice(&fs::read(run.join("result.json")).unwrap()).unwrap();
    assert!(!saved.no_verify);
    assert_eq!(saved.status, TerminationReason::Optimal);
}

#[test]
fn input_archiving_is_opt_in_for_solve_and_config() {
    for flag in [false, true] {
        let fixture = Fixture::new();
        let mut cmd = fixture.solve("", 5.0, true, "json");
        if flag {
            cmd.arg("--keep-input");
        } else {
            fs::write(
                fixture.temp.path().join("config.toml"),
                "[solver]\nkeep_input = true\n",
            )
            .unwrap();
        }
        checked(cmd.output().unwrap(), 0);
        let root = fixture.root();
        assert_eq!(
            fs::read_to_string(root.join("input/model.mps")).unwrap(),
            MPS
        );
        let meta = fs::read_to_string(root.join("input/model.meta.json")).unwrap();
        assert!(meta.contains("column_order"));
        assert!(!root.join("tools/bin/rift").exists());
    }
}

#[test]
fn invalid_model_leaves_no_frozen_copy() {
    let fixture = Fixture::new();
    fs::write(&fixture.model, "not an MPS file").unwrap();
    let output = fixture.solve("", 5.0, true, "json").output().unwrap();
    assert!(!output.status.success());
    assert!(!fixture.root().join("input/model.mps").exists());
    assert!(!fixture.root().join("tools/bin/rift").exists());
    assert!(fixture.model.is_file());
}

#[test]
fn solve_requires_shared_python_even_with_download_approval() {
    let fixture = Fixture::new();
    for backends in ["highs", "cp-sat"] {
        let mut cmd = fixture.solve("", 5.0, true, "json");
        cmd.env_remove("RIFT_TEST_FIXTURES")
            .args(["--yes", "--agent-backends", backends]);
        if backends == "cp-sat" {
            cmd.arg("--no-verify");
        }
        let output = cmd.output().unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            error.contains("Shared Python environment") && error.contains("rift setup"),
            "{error}"
        );
        assert!(!fixture.temp.path().join("dependencies").exists());
        assert!(!fixture.temp.path().join("runs").exists());
    }
}

#[test]
fn solves_frozen_input_and_persists_the_verified_result_and_events() {
    let fixture = Fixture::new();
    let actual = fixture.temp.path().join("explicit-result.json");
    fs::write(&actual, "stale copy").unwrap();
    let solved = checked(
        fixture
            .solve("", 5.0, false, "json")
            .arg("--output")
            .arg(&actual)
            .output()
            .unwrap(),
        0,
    );
    assert_eq!(solved.schema_version, 3);
    assert_eq!(solved.status, TerminationReason::Optimal);
    assert_eq!(solved.primal_bound.unwrap().get(), 4.0);
    assert_eq!(solved.dual_bound.unwrap().get(), 4.0);
    assert!(matches!(
        solved.baseline.status,
        LaneStatus::Completed | LaneStatus::Cancelled
    ));
    let root = fixture.root();
    let persisted: SolveResult = serde_json::from_slice(&fs::read(&actual).unwrap()).unwrap();
    assert_eq!(solved, persisted);
    assert!(!root.join("input/model.mps").exists());
    assert!(!root.join("tools/bin/rift").exists());
    assert_eq!(fs::read_to_string(&fixture.model).unwrap(), MPS);
    let meta: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("input/model.meta.json")).unwrap()).unwrap();
    assert_eq!(meta["model_hash"], solved.model_id.to_string());
    assert_eq!(meta["input_bytes"], MPS.len());
    assert_eq!(meta["num_columns"], 1);
    assert!(meta.get("column_order").is_none());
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
    assert!(manifest["resources"]["threads"].as_u64().unwrap() > 0);
    for key in ["baseline_threads", "adaptive_threads", "lane_cgroups"] {
        assert!(manifest["resources"].get(key).is_none());
    }
}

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
        .solve("many_bounds", 4.0, true, "jsonl")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Includes worker/CLI preflight before the solver clock starts.
    let deadline = Instant::now() + Duration::from_secs(12);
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
fn reports_omit_evidence_and_only_proof_directories_can_be_submitted() {
    let fixture = Fixture::new();
    for args in [
        &["bound", "--value", "4"][..],
        &["infeasible"],
        &["unbounded"],
    ] {
        let report = fixture.rift().arg("report").args(args).output().unwrap();
        assert_eq!(report.status.code(), Some(1)); // parsed, outside a solve
        let obsolete = fixture
            .rift()
            .arg("report")
            .args(args)
            .args(["--evidence", "file"])
            .output()
            .unwrap();
        assert_eq!(obsolete.status.code(), Some(2));
    }
    for args in [["report", "optimal"], ["proof", "finish"]] {
        assert_eq!(
            fixture.rift().args(args).output().unwrap().status.code(),
            Some(2)
        );
    }
}

#[test]
fn no_verify_solves_without_lean_and_records_the_trust_boundary() {
    use rift_core::{claim::TrustLevel, proof::ProofState};
    for (agent, reason) in [
        ("direct_bound", TerminationReason::Optimal),
        ("direct_infeasible", TerminationReason::Infeasible),
        ("direct_unbounded", TerminationReason::Unbounded),
    ] {
        let fixture = Fixture::new();
        let mut cmd = fixture.solve("limit", 10.0, agent != "direct_infeasible", "json");
        if agent == "direct_unbounded" {
            fs::write(
                fixture.temp.path().join("config.toml"),
                "[solver]\nno_verify=true\n",
            )
            .unwrap();
        } else {
            cmd.arg("--no-verify");
        }
        let result = checked(
            cmd.env("RIFT_TEST_CODEX_SCENARIO", agent)
                .env("RIFT_LEAN_PREFIX", fixture.temp.path().join("unavailable"))
                .output()
                .unwrap(),
            0,
        );
        assert_eq!(result.status, reason, "{agent}: {result:?}");
        assert!(result.no_verify);
        assert_eq!(result.termination.trust, Some(TrustLevel::AgentReported));
        assert_eq!(result.proof, ProofState::default());
        assert!(result.proof_finished_ms.is_none() && result.binding.is_none());
        if agent == "direct_bound" {
            assert_eq!(result.primal_trust, Some(TrustLevel::MiplibVerified));
            assert_eq!(result.primal_bound.unwrap().get(), 4.0);
            assert_eq!(result.dual_trust, Some(TrustLevel::AgentReported));
            assert_eq!(result.dual_bound.unwrap().get(), 3.9999);
            let view = result.display_bounds();
            assert_eq!(view.dual.unwrap().trust, TrustLevel::AgentReported);
            assert_eq!(view.gap, result.gap);
            assert!(view.provisional.is_none());
        }
        let root = fixture.root();
        let read_json = |name: &str| {
            serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(name)).unwrap())
                .unwrap()
        };
        assert_eq!(read_json("manifest.json")["controller"]["no_verify"], true);
        assert_eq!(
            read_json("input/status.json")["snapshot"]["no_verify"],
            true
        );
        assert_eq!(read_json("result.json")["no_verify"], true);
        assert!(
            fs::read_to_string(root.join("config.toml"))
                .unwrap()
                .contains("no_verify = true")
        );
        let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
        for forbidden in ["proof_goal_changed", "replay_preloaded", "binding_updated"] {
            assert!(!events.contains(forbidden), "{forbidden}");
        }
    }
}

#[test]
fn agent_unbounded_report_creates_a_goal_without_terminating() {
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
    assert!(!result.no_verify);
    assert_eq!(result.status, TerminationReason::TimeLimit);
    assert!(result.proof_finished_ms.is_none());
    assert_eq!(
        result.proof.goal.unwrap().kind,
        rift_core::proof::GoalKind::Unbounded
    );
    assert!(!fixture.root().join("artifacts/evidence").exists());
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
fn observer_reports_binding_retries_without_bound_changes_or_a_finish() {
    let fixture = Fixture::new();
    fs::write(
        fixture.temp.path().join("config.toml"),
        "[observer]\nstart_delay_seconds=0\nmin_interval_seconds=1\nmax_interval_seconds=30\n",
    )
    .unwrap();
    let output = fixture
        .rift()
        .arg("solve")
        .arg(&fixture.model)
        .args([
            "--no-tui",
            "--language",
            "zh",
            "--format",
            "jsonl",
            "--time-limit",
            // Leave time for both subprocess submissions and the next Observer interval.
            "10",
        ])
        .env("RIFT_TEST_SCENARIO", "limit")
        .env("RIFT_TEST_CODEX_SCENARIO", "binding_progress")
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
    let checks: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "binding_updated")
        .map(|e| {
            (
                e["binding"]["revision"].as_u64().unwrap(),
                e["binding"]["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        checks,
        [
            (1, "checking"),
            (1, "failed"),
            (2, "checking"),
            (2, "failed")
        ],
        "{events:#?}"
    );
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "observer_report"
                && e["text"] == "The second model binding failed."),
        "{events:#?}"
    );
    assert!(!events.iter().any(|e| e["type"] == "proof_finished"));
    assert_eq!(events.last().unwrap()["status"], "time_limit");
}

#[test]
fn observer_failure_uses_deterministic_reports_and_preserves_solver_progress() {
    let fixture = Fixture::new();
    fs::write(
        fixture.temp.path().join("config.toml"),
        "[observer]\nstart_delay_seconds=0\nmin_interval_seconds=1\nmax_interval_seconds=1\n",
    )
    .unwrap();
    let output = fixture
        .rift()
        .arg("solve")
        .arg(&fixture.model)
        // Startup may fail before the worker publishes its bound. Allow the next
        // progress summary to include it in either startup order.
        .args(["--no-tui", "--format", "jsonl", "--time-limit", "4"])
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
    let summaries: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "observer_report" && e["source"] == "controller_summary")
        .filter_map(|e| e["text"].as_str())
        .collect();
    assert!(
        summaries
            .iter()
            .any(|t| t.contains("Effective dual 4") || t.contains("对偶界 4")),
        "{summaries:#?}"
    );
    // Even without new solver events, the next heartbeat is at least a second later.
    assert!(
        summaries
            .get(1)
            .is_some_and(|t| !t.starts_with("0 s elapsed") && !t.starts_with("已用时 0 秒")),
        "{summaries:#?}"
    );
    assert_eq!(events.last().unwrap()["result"]["dual_bound"], 4.0);
    assert_eq!(events.last().unwrap()["status"], "time_limit");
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
fn unfinished_run_preserves_twenty_percent_gap_with_or_without_observer() {
    use rift_core::{claim::TrustLevel, event::Lane};
    for observe in [true, false] {
        let f = Fixture::new();
        fs::write(
            f.temp.path().join("config.toml"),
            "[observer]\nstart_delay_seconds=0\n",
        )
        .unwrap();
        let mut command = f.rift();
        command
            .arg(&f.model)
            .args(["--no-tui", "--time-limit", "8"]);
        if observe {
            command.args(["--format", "json"]);
        } else {
            command.args(["--no-observer", "--language", "zh"]);
        }
        let output = command
            .env("RIFT_TEST_SCENARIO", "incumbent_hold")
            .env("RIFT_TEST_CODEX_SCENARIO", "open_gap")
            .output()
            .unwrap();
        let result = if observe {
            checked(output, 0)
        } else {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let text = String::from_utf8(output.stdout).unwrap();
            for label in [
                "时间耗尽",
                "最佳可行解 4",
                "可用下界 未知",
                "Agent 报告 3.2",
                "20%",
                "尚未证明",
                "best.sol",
            ] {
                assert!(text.contains(label), "{text}");
            }
            serde_json::from_slice(&fs::read(f.root().join("result.json")).unwrap()).unwrap()
        };
        assert_eq!(result.status, TerminationReason::TimeLimit);
        assert!(
            f.root()
                .join("adaptive/workspace/no-goal-rejected")
                .is_file()
        );
        assert!(result.proof_finished_ms.is_none());
        assert_eq!(result.primal_bound.unwrap().get(), 4.0);
        assert_eq!(result.dual_bound.unwrap().get(), 3.2);
        assert!((result.relative_gap.unwrap().get() - 0.2).abs() < 1e-12);
        assert_eq!(result.primal_source, Some(Lane::Baseline));
        assert_eq!(result.dual_source, Some(Lane::Adaptive));
        assert_eq!(result.primal_trust, Some(TrustLevel::MiplibVerified));
        assert_eq!(result.dual_trust, Some(TrustLevel::AgentReported));
        let view = result.display_bounds();
        assert_eq!(view.provisional.unwrap().gap, result.gap);
        assert_eq!(view.dual.map(|d| d.value), result.baseline.dual_bound);
        let mut archived = result.clone();
        archived.baseline.dual_bound = None;
        assert_eq!(
            archived.display_bounds().gap,
            rift_core::bounds::Gap::Unknown
        );
        archived.baseline.dual_bound = Some(3.0.try_into().unwrap());
        assert_eq!(archived.display_bounds().gap.finite().unwrap().get(), 0.25);
        archived.primal_trust = None;
        assert_eq!(
            archived.display_bounds().gap,
            rift_core::bounds::Gap::Unknown
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(f.root().join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["observer"].is_object(), observe);
        assert!(manifest.get("proof").is_none());
    }
}

#[test]
#[ignore = "requires RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES"]
fn real_lean_replay_requires_binding_and_rejects_replaced_model_dependencies() {
    use rift_core::{claim::TrustLevel, proof::ProofStatus};
    let f = Fixture::with_lean();
    fs::write(&f.model, include_bytes!("../../../examples/demand.mps")).unwrap();
    let result = checked(
        f.solve("limit", 160., true, "json")
            .env(
                "RIFT_LEAN_PREFIX",
                std::env::var_os("RIFT_LEAN_PREFIX").unwrap(),
            )
            .args(["--relative-gap", "0.01"])
            .env("RIFT_TEST_CODEX_SCENARIO", "replay_real")
            .output()
            .unwrap(),
        0,
    );
    let root = f.root();
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let transcript = fs::read_to_string(root.join("adaptive/stderr.log")).unwrap_or_default();
    assert_eq!(
        result.status,
        TerminationReason::Optimal,
        "{events}\n{transcript}"
    );
    assert_eq!(result.termination.trust, Some(TrustLevel::LeanReplayed));
    history::check_lean_record(&f, &result);
    let binding = result.binding.as_ref().unwrap();
    assert_eq!(binding.status, rift_core::event::BindingStatus::Passed);
    assert!(binding.base_model_hash.is_some());
    assert_eq!(binding.revision, 1);
    assert_eq!(result.proof.status, ProofStatus::Verified);
    assert_eq!(result.proof.attempts, 3);
    assert!(events.contains("binding_mismatch"));
    assert!(result.proof.source_ms.unwrap() <= result.proof.goal_ms.unwrap());
    assert!(result.proof.preload_ms.is_some());
    let replay = result.proof.replay.as_ref().unwrap();
    assert_eq!(replay.binding_revision, Some(binding.revision));
    assert_eq!(replay.base_model_hash, binding.base_model_hash);
    assert_eq!(replay.native_axiom_count, 2);
    for tactic in ["decide", "bv_decide"] {
        assert!(
            replay
                .native_axioms
                .iter()
                .any(|a| a.contains(&format!("._native.{tactic}.")))
        );
    }
    let published = events.find("\"type\":\"proof_goal_published\"").unwrap();
    let ready = events.find("\"type\":\"proof_goal_ready\"").unwrap();
    assert!(published < ready);
    assert_eq!(events.matches("\"kind\":\"proof_goal\"").count(), 1);
    assert_eq!(result.dual_bound.unwrap().get(), 2.97);
    assert_eq!(result.adaptive.dual_bound.unwrap().get(), 3.);
    assert_eq!(result.relative_gap.unwrap().get(), 0.01);
    assert!(result.proof_finished_ms.is_some());
    assert!(events.contains("forbidden_axiom"));
    let path = root.join(format!(
        "artifacts/proofs/{}.bin",
        result.proof.snapshot.unwrap()
    ));
    assert!(path.metadata().unwrap().permissions().readonly());
    assert_eq!(
        rift_core::ArtifactId::of(&fs::read(path).unwrap()),
        result.proof.snapshot.unwrap()
    );
    eprintln!("Replay result {:?}", result.proof);
}

#[test]
#[ignore = "requires RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES, plus a working host sandbox"]
fn real_lean_binding_rebuilds_a_frozen_source_snapshot_and_retries() {
    use rift_core::{claim::TrustLevel, event::BindingStatus};
    let f = Fixture::with_lean();
    fs::write(&f.model, include_bytes!("../../../examples/demand.mps")).unwrap();
    let result = checked(
        f.solve("limit", 240.0, true, "json")
            .env(
                "RIFT_LEAN_PREFIX",
                std::env::var_os("RIFT_LEAN_PREFIX").unwrap(),
            )
            .env("RIFT_TEST_CODEX_SCENARIO", "binding_real")
            .output()
            .unwrap(),
        0,
    );
    let root = f.root();
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let transcript = fs::read_to_string(root.join("adaptive/stderr.log")).unwrap_or_default();
    assert_eq!(
        result.status,
        TerminationReason::Optimal,
        "{events}\n{transcript}"
    );
    assert_eq!(result.termination.trust, Some(TrustLevel::LeanReplayed));
    let binding = result.binding.unwrap();
    assert_eq!(binding.status, BindingStatus::Passed);
    assert_eq!(binding.revision, 2);
    let replay = result.proof.replay.unwrap();
    assert_eq!(replay.binding_revision, Some(2));
    assert_eq!(replay.base_model_hash, binding.base_model_hash);
    assert!(!root.join("bindings/2/built/.base-model").exists());
    let receipt = |revision| -> serde_json::Value {
        serde_json::from_slice(
            &fs::read(root.join(format!("bindings/{revision}/receipt.json"))).unwrap(),
        )
        .unwrap()
    };
    let bad = receipt(1);
    assert!(
        bad["detail"].as_str().unwrap().contains("column X domain"),
        "{bad}"
    );
    let good = receipt(2);
    assert_eq!(good["verdict"], "passed");
    assert_eq!(good["exporter"], "native");
    assert_eq!(good["model_execution"], "native");
    assert!(!root.join("tools/rift-export").exists());
    assert_eq!(good["revision"], binding.revision);
    assert_eq!(good["snapshot"], binding.snapshot.to_string());
    assert_ne!(good["snapshot"], bad["snapshot"]);
    assert_ne!(good["model_decl_identity"], bad["model_decl_identity"]);
    assert_eq!(good["variable_map"], serde_json::json!([0, 1]));
    assert_eq!(good["dependencies"].as_object().unwrap().len(), 2);
    assert!(good["dependencies"]["Data.Parameters"].is_string());
    assert_eq!(good["original_mps_hash"], result.model_id.to_string());
    assert_eq!(good["session_id"], result.session_id.to_string());
    let path = root.join(format!(
        "artifacts/model-sources/{}.jsonl",
        binding.snapshot
    ));
    assert!(path.metadata().unwrap().permissions().readonly());
    assert_eq!(
        rift_core::ArtifactId::of(&fs::read(path).unwrap()),
        binding.snapshot
    );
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

#[test]
#[ignore = "requires RIFT_LEAN_PREFIX, RIFT_MATHLIB_PACKAGES, RIFT_PYTHON with pinned solvers and host sandbox"]
fn real_lean_solver_premises_expand_once_at_solve_and_never_during_replay() {
    let f = Fixture::with_lean();
    fs::write(&f.model, include_bytes!("../../../examples/demand.mps")).unwrap();
    let cmd = f
        .solve("limit", 180., true, "json")
        .env(
            "RIFT_LEAN_PREFIX",
            std::env::var_os("RIFT_LEAN_PREFIX").unwrap(),
        )
        .env(
            "RIFT_TEST_SOLVER_PYTHON",
            std::env::var_os("RIFT_PYTHON").unwrap(),
        )
        .args(["--relative-gap", "0.01", "--agent-backends", "open"])
        .env("RIFT_TEST_CODEX_SCENARIO", "solver_real")
        .output()
        .unwrap();
    let root = f.root();
    let transcript = fs::read_to_string(root.join("adaptive/stderr.log")).unwrap_or_default();
    eprintln!("{transcript}");
    let result = checked(cmd, 0);
    history::check_lean_record(&f, &result);
    let verdict = result.proof.replay.as_ref().unwrap();
    eprintln!(
        "Conditional Replay took {} ms including {} ms of solver checks",
        verdict.total_ms, verdict.solver_check_ms
    );
    assert_eq!(result.status, TerminationReason::Optimal);
    assert_eq!(result.proof.attempts, 5);
    assert_eq!(result.proof.status, rift_core::proof::ProofStatus::Verified);
    assert_eq!(verdict.native_axiom_count, 1);
    assert!(verdict.native_axioms[0].contains("start._native.native_decide.ax_"));
    assert_eq!(verdict.solver_premise_count, 6);
    let deps = &verdict.solver_dependencies;
    assert_eq!(deps.len(), 6);
    assert!(
        deps.iter()
            .all(|d| d.model_key.len() == 64 && d.session_id == result.session_id)
    );
    assert_ne!(deps[0].request_id, deps[1].request_id);
    assert_ne!(deps[0].model_key, deps[1].model_key);
    assert_eq!(deps[0].model_hash, deps[1].model_hash);
    assert_eq!(deps[0].request_id, deps[5].request_id);
    assert_eq!(deps[2].normalized_bound.as_deref(), Some("-5/2"));
    assert_eq!(deps[2].offset, "1/2");
    assert_eq!(deps[2].sense, "max");
    assert_eq!(deps[3].native_status, "kUnbounded");
    // The same constructor was solved with opposite objective senses.
    let receipt = |index: usize| -> serde_json::Value {
        let path = root
            .join("tools/solves")
            .join(&deps[index].request_id)
            .join("receipt.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let (max, min) = (receipt(2), receipt(3));
    assert_eq!(receipt(1)["modelSummary"], "sub 0");
    assert_eq!(receipt(4)["modelSummary"], "capped Bool.true");
    assert_eq!(min["reusedDeclarations"], true);
    assert_eq!(min["declarationsHash"], max["declarationsHash"]);
    assert_ne!(min["applicationHash"], max["applicationHash"]);
    assert_ne!(deps[2].model_key, deps[3].model_key);
    assert_eq!(deps[4].native_status, "INFEASIBLE");
    assert_eq!(deps[5].required.as_deref(), Some("297/100"));
    assert_eq!(fs::read_dir(root.join("tools/solves")).unwrap().count(), 5);
    let log = fs::read_to_string(root.join("model-expansions.jsonl")).unwrap();
    // sub, baseModel, capped and scalar need separate native libraries.
    // The second scalar call changes only the argument.
    let reuse: Vec<_> = log
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["reusedExporter"]
                .as_bool()
                .unwrap()
        })
        .collect();
    assert_eq!(reuse, [false, false, false, false, true]);
    let native_log = fs::read_to_string(root.join("tools/export.log")).unwrap();
    assert_eq!(
        native_log.matches("model dependencies in").count(),
        4,
        "{native_log}"
    );
    for dep in deps {
        assert_eq!(log.matches(&dep.request_id).count(), 1);
    }
    assert!(
        result
            .termination
            .detail
            .unwrap()
            .contains("session solver records")
    );
}
