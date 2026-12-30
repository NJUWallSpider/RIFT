use super::*;
use rift_core::{claim::TrustLevel, event::Lane, proof::ProofStatus};
use serde_json::Value;

fn alone(f: &Fixture, agent: &str, limit: f64) -> Command {
    let mut command = f.solve("crash", limit, true, "json");
    command
        .arg("--no-baseline")
        .args(["--adaptive-threads", "2"])
        .env("RIFT_WORKER_DIR", f.temp.path().join("missing-workers"))
        .env("RIFT_TEST_CODEX_SCENARIO", agent);
    command
}

fn check_solo(f: &Fixture, result: &SolveResult) {
    assert_eq!(result.schema_version, 4);
    assert_eq!(result.baseline.status, LaneStatus::Disabled);
    assert!(result.baseline.backend.is_none() && result.baseline.native_exit.is_none());
    assert!(result.baseline.primal_bound.is_none() && result.baseline.dual_bound.is_none());
    let root = f.root();
    assert!(!root.join("input/baseline.log").exists());
    assert!(!root.join("baseline/injected").exists());
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema_version"], 4);
    assert!(manifest["baseline"].is_null());
    assert_eq!(manifest["controller"]["no_baseline"], true);
    assert_eq!(manifest["resources"]["threads"], 2);
    assert_eq!(manifest["resources"]["baseline_threads"], 0);
    assert_eq!(manifest["resources"]["adaptive_threads"], 2);
    let config = fs::read_to_string(root.join("config.toml")).unwrap();
    assert!(config.contains("no_baseline = true") && config.contains("inject_solutions = false"));
    let context = fs::read_to_string(root.join("input/context.md")).unwrap();
    assert!(context.contains("\"baseline\": null") && !context.contains("baseline.log"));
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    assert!(!events.contains("\"lane\":\"baseline\""));
}

#[test]
fn adaptive_only_still_checks_solutions_in_comparison_mode() {
    let f = Fixture::new();
    let result = checked(
        alone(&f, "direct_bound", 10.)
            .arg("--no-verify")
            .output()
            .unwrap(),
        0,
    );
    check_solo(&f, &result);
    assert!(result.no_verify);
    assert_eq!(result.primal_trust, Some(TrustLevel::MiplibVerified));
    assert_eq!(result.primal_source, Some(Lane::Adaptive));
    assert_eq!(result.termination.trust, Some(TrustLevel::AgentReported));
    assert_eq!(result.status, TerminationReason::Optimal);
}

#[test]
fn adaptive_only_does_not_accept_an_unproved_matching_bound() {
    let f = Fixture::new();
    let result = checked(alone(&f, "solo_bound", 10.).output().unwrap(), 0);
    check_solo(&f, &result);
    assert!(!result.no_verify);
    assert_eq!(result.status, TerminationReason::TimeLimit);
    assert_eq!(result.primal_trust, Some(TrustLevel::MiplibVerified));
    assert_eq!(result.dual_trust, Some(TrustLevel::AgentReported));
    assert!(result.display_bounds().dual.is_none());
    assert!(result.proof.goal.is_some() && result.proof_finished_ms.is_none());
    assert!(result.termination.trust.is_none());
    assert!(f.root().join("artifacts/solutions/best.sol").is_file());
}

#[test]
fn adaptive_only_finishes_after_the_retry_instead_of_waiting_for_a_worker() {
    let f = Fixture::new();
    let result = checked(alone(&f, "blocked_again", 12.).output().unwrap(), 0);
    check_solo(&f, &result);
    assert_eq!(result.status, TerminationReason::Exhausted);
    assert_eq!(result.adaptive.goal.as_ref().unwrap().resume_count, 1);
}

#[test]
fn adaptive_only_preserves_the_mode_for_start_and_config_reuse() {
    let f = Fixture::new();
    fs::write(
        f.temp.path().join("config.toml"),
        "[solver]\nno_baseline=true\nno_verify=true\n[resources]\nthreads=2\n",
    )
    .unwrap();
    let out = f
        .rift()
        .arg("start")
        .arg(&f.model)
        .args(["--time-limit", "10", "--no-tui"])
        .env("RIFT_WORKER_DIR", f.temp.path().join("none"))
        .env("RIFT_TEST_CODEX_SCENARIO", "direct_bound")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("--no-baseline"));
    let result: SolveResult =
        serde_json::from_slice(&fs::read(f.root().join("result.json")).unwrap()).unwrap();
    check_solo(&f, &result);
    let out = f
        .solve("", 5., true, "json")
        .args(["--baseline-threads", "2"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--baseline-threads"));
}

#[test]
#[ignore = "requires RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES"]
fn real_lean_adaptive_only_requires_binding_and_replay() {
    let f = Fixture::with_lean();
    fs::write(&f.model, include_bytes!("../../../../examples/demand.mps")).unwrap();
    let result = checked(
        alone(&f, "replay_real", 160.)
            .env(
                "RIFT_LEAN_PREFIX",
                std::env::var_os("RIFT_LEAN_PREFIX").unwrap(),
            )
            .args(["--relative-gap", "0.01"])
            .output()
            .unwrap(),
        0,
    );
    check_solo(&f, &result);
    assert!(!result.no_verify);
    assert_eq!(result.status, TerminationReason::Optimal);
    assert_eq!(result.termination.trust, Some(TrustLevel::LeanReplayed));
    assert_eq!(result.proof.status, ProofStatus::Verified);
    assert!(result.proof_finished_ms.is_some());
    history::check_lean_record(&f, &result);
    let replay = result.proof.replay.unwrap();
    let binding = result.binding.unwrap();
    assert_eq!(replay.binding_revision, Some(binding.revision));
    assert_eq!(replay.base_model_hash, binding.base_model_hash);
}

#[test]
fn adaptive_only_observer_omits_the_baseline_log_and_reports_real_progress() {
    let f = Fixture::new();
    fs::write(
        f.temp.path().join("config.toml"),
        "[observer]\nstart_delay_seconds=0\n",
    )
    .unwrap();
    let output = f
        .rift()
        .arg("solve")
        .arg(&f.model)
        .args([
            "--no-baseline",
            "--no-tui",
            "--format",
            "jsonl",
            "--time-limit",
            "5",
        ])
        .env("RIFT_WORKER_DIR", f.temp.path().join("missing-workers"))
        .env("RIFT_TEST_CODEX_SCENARIO", "await_stop")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "observer_report" && e["source"] == "observer")
    );
    let result = &events.last().unwrap()["result"];
    assert_eq!(result["schema_version"], 4);
    assert_eq!(result["baseline"]["status"], "disabled");
    assert_eq!(result["status"], "time_limit");
    assert!(result["solution_artifact"].is_null());
}

#[test]
fn adaptive_only_explicit_start_supports_both_flags() {
    let f = Fixture::new();
    let out = f
        .rift()
        .arg("start")
        .arg(&f.model)
        .args([
            "--no-baseline",
            "--no-verify",
            "--time-limit",
            "10",
            "--no-tui",
        ])
        .env("RIFT_WORKER_DIR", f.temp.path().join("none"))
        .env("RIFT_TEST_CODEX_SCENARIO", "direct_bound")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && text.contains("--no-baseline") && text.contains("--no-verify"),
        "{text}"
    );
}
