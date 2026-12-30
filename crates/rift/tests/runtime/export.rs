use super::*;
use serde_json::Value;

#[test]
fn invalid_export_paths_are_rejected_before_preparation() {
    let f = Fixture::new();
    let dir = f.temp.path();
    fs::hard_link(&f.model, dir.join("alias")).unwrap();
    symlink(&f.model, dir.join("link")).unwrap();
    for target in [
        dir.join("absent/copy.json"),
        dir.to_path_buf(),
        f.model.clone(),
        dir.join("./input model.mps"),
        dir.join("alias"),
        dir.join("link"),
    ] {
        let output = f
            .solve("", 5., true, "json")
            .arg("--output")
            .arg(&target)
            .env("RIFT_CODEX_PATH", dir.join("unavailable"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.contains("--output") && error.contains(&*target.to_string_lossy()),
            "{error}"
        );
        assert!(output.stdout.is_empty());
        assert!(!dir.join("runs").exists());
        assert_eq!(fs::read_to_string(&f.model).unwrap(), MPS);
    }
}

fn change_during_run(f: &Fixture, format: &str, change: impl FnOnce(&Path, &Path)) -> Output {
    let destination = f.temp.path().join("extra copy");
    fs::create_dir(&destination).unwrap();
    let mut child = f
        .solve("export_gate", 15., true, format)
        .env("RIFT_TEST_CODEX_SCENARIO", "await_stop")
        .arg("--output")
        .arg(destination.join("result.json"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let run = fs::read_dir(f.temp.path().join("runs"))
            .ok()
            .and_then(|mut dirs| dirs.next())
            .and_then(Result::ok)
            .map(|e| e.path());
        if let Some(root) = run.filter(|p| p.join("baseline/ready").exists()) {
            change(&root, &destination);
            fs::write(root.join("baseline/continue"), "").unwrap();
            break;
        }
        if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            let _ = child.kill();
            panic!(
                "worker failed to reach export gate: {:?}",
                child.wait_with_output().unwrap()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn export_failure_preserves_the_primary_result_and_terminal_event() {
    for format in ["json", "jsonl", "text"] {
        let f = Fixture::new();
        let output = change_during_run(&f, format, |_, dest| fs::remove_dir(dest).unwrap());
        assert_eq!(output.status.code(), Some(1));
        let path = f.root().canonicalize().unwrap().join("result.json");
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["status"], "optimal");
        let stdout = String::from_utf8(output.stdout).unwrap();
        match format {
            "json" => assert_eq!(serde_json::from_str::<Value>(&stdout).unwrap(), saved),
            "jsonl" => {
                let events: Vec<Value> = stdout
                    .lines()
                    .map(|s| serde_json::from_str(s).unwrap())
                    .collect();
                assert_eq!(
                    events
                        .iter()
                        .filter(|e| e["type"] == "session_finished")
                        .count(),
                    1
                );
                assert_eq!(events.last().unwrap()["result"], saved);
            }
            _ => assert!(stdout.contains(path.to_str().unwrap()), "{stdout}"),
        }
        let error = String::from_utf8(output.stderr).unwrap();
        for expected in [
            "--output",
            "extra copy",
            path.to_str().unwrap(),
            saved["session_id"].as_str().unwrap(),
        ] {
            assert!(error.contains(expected), "{error}");
        }
    }
}

#[test]
fn changing_an_export_to_an_input_alias_never_replaces_the_model() {
    let f = Fixture::new();
    let output = change_during_run(&f, "json", |_, destination| {
        fs::hard_link(&f.model, destination.join("result.json")).unwrap();
    });
    let result = checked(output, 1);
    assert_eq!(result.status, TerminationReason::Optimal);
    assert_eq!(fs::read_to_string(&f.model).unwrap(), MPS);
    assert_eq!(
        fs::read_to_string(f.temp.path().join("extra copy/result.json")).unwrap(),
        MPS
    );
}

#[test]
fn primary_result_failure_never_announces_a_saved_result() {
    let f = Fixture::new();
    let output = change_during_run(&f, "jsonl", |root, _| {
        fs::create_dir(root.join("result.json")).unwrap();
    });
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("result.json"), "{error}");
    assert!(
        !String::from_utf8(output.stdout)
            .unwrap()
            .contains("session_finished")
    );
    assert!(!f.temp.path().join("extra copy/result.json").exists());
}

#[test]
fn closing_jsonl_early_preserves_the_session() {
    let f = Fixture::new();
    let mut child = f
        .solve("", 5., true, "jsonl")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    assert!(child.wait().unwrap().success());
    assert!(f.root().join("result.json").is_file());
}
