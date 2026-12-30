use super::*;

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
