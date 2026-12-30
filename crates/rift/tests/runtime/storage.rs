use super::*;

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
