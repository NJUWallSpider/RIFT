use super::*;
use serde_json::Value;

fn history(f: &Fixture, args: &[&str]) -> Output {
    let out = f
        .rift()
        .current_dir(f.temp.path())
        .args(args)
        .env("RIFT_CODEX_PATH", "/absent/codex")
        .env("RIFT_WORKER_DIR", "/absent/workers")
        .env("RIFT_LEAN_PREFIX", "/absent/lean")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn result(f: &Fixture) -> String {
    let r = checked(f.solve("", 5.0, true, "json").output().unwrap(), 0);
    assert!(r.solution_hash.is_some());
    r.session_id.to_string()
}

fn json(file: &Path) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}

#[test]
fn recover_and_verify_from_a_fresh_terminal() {
    let f = Fixture::new();
    let id = result(&f);
    let root = f.root();
    assert!(!root.join("input/model.mps").exists());
    assert!(json(&root.join("manifest.json"))["started_at_unix_ms"].is_u64());
    let rows = history(&f, &["runs", "list", "--language", "zh", "--limit", "1"]);
    let list = String::from_utf8(rows.stdout).unwrap();
    for label in [&id[..8], "Test", "最优", "4", "UTC", "求解器"] {
        assert!(list.contains(label), "{list}");
    }
    let show = history(&f, &["runs", "show", &id[..8], "--language", "zh"]);
    let text = String::from_utf8(show.stdout).unwrap();
    for item in [
        &id,
        "MIPLIB",
        "最佳可行解",
        "判停依据",
        "config.toml",
        "events.jsonl",
        "best.sol",
        "Adaptive",
        "Token",
        "Adaptive 未知",
        "Observer 关闭",
        "0.01%",
        "未重新执行",
    ] {
        assert!(text.contains(item), "{text}");
    }
    for key in [id.as_str(), &id[..8], root.to_str().unwrap()] {
        let out = history(&f, &["runs", "show", key, "--format", "json"]);
        assert_eq!(out.stdout, fs::read(root.join("result.json")).unwrap());
    }
    let out = history(&f, &["verify", "input model.mps", "--run", &id[..8]]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["accepted"], true);
    assert_eq!(doc["quality"]["objective"], 4.0);
    assert_eq!(doc["trust"], "miplib_verified");
    assert_eq!(doc["model_id"], json(&root.join("result.json"))["model_id"]);
    let positional = history(
        &f,
        &[
            "verify",
            "input model.mps",
            root.join("artifacts/solutions/best.sol").to_str().unwrap(),
        ],
    );
    assert_eq!(positional.stdout, out.stdout);
    let both = f
        .rift()
        .arg("verify")
        .arg(&f.model)
        .args(["file.sol", "--run", &id])
        .output()
        .unwrap();
    assert_eq!(both.status.code(), Some(2));
    let neither = f.rift().arg("verify").arg(&f.model).output().unwrap();
    assert_eq!(neither.status.code(), Some(2));
}

#[test]
fn verify_refuses_a_different_model_solution_or_record_without_checking() {
    let f = Fixture::new();
    let id = result(&f);
    let root = f.root();
    let reject = |what: &str| {
        let out = f
            .rift()
            .arg("verify")
            .arg(&f.model)
            .args(["--run", &id])
            .env("RIFT_SOLCHECKER_PATH", "/absent/checker")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(text.contains(what), "{text}");
        assert!(out.stdout.is_empty());
    };
    fs::write(&f.model, format!("{MPS}\n")).unwrap();
    reject("model_id");
    fs::write(&f.model, MPS).unwrap();
    let path = root.join("artifacts/solutions/best.sol");
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"x 4\nchanged").unwrap();
    reject("solution_hash");
    let path = root.join("result.json");
    let mut doc = json(&path);
    doc["solution_artifact"] = "../another.sol".into();
    fs::write(&path, doc.to_string()).unwrap();
    reject("solution_artifact");
    doc["solution_artifact"] = "artifacts/solutions/best.sol".into();
    doc["session_id"] = "00000000-0000-0000-0000-000000000001".into();
    fs::write(&path, doc.to_string()).unwrap();
    reject("session_id");
}

#[test]
fn list_survives_incomplete_ambiguous_legacy_and_damaged_records() {
    let f = Fixture::new();
    let empty = history(&f, &["runs", "list"]);
    assert!(String::from_utf8(empty.stdout).unwrap().contains("No runs"));
    assert!(!f.temp.path().join("runs").exists());
    let id = result(&f);
    let root = f.root();
    let path = root.join("manifest.json");
    let mut old = json(&path);
    old.as_object_mut().unwrap().remove("started_at_unix_ms");
    fs::write(&path, old.to_string()).unwrap();
    let mk = |suffix: u64| {
        let dir = root.with_file_name(format!("{}-aaaa-bbbb-cccc-{suffix:012}", &id[..8]));
        fs::create_dir(&dir).unwrap();
        dir
    };
    let interrupted = mk(1);
    let active = mk(2);
    let lock = fs::File::create(active.join("run.lock")).unwrap();
    lock.lock().unwrap();
    fs::write(mk(3).join("result.json"), "{").unwrap();
    let unsupported = mk(4);
    fs::write(unsupported.join("result.json"), r#"{"schema_version":44}"#).unwrap();
    let script = history(&f, &["runs", "list", "--format", "json"]);
    let list: Value = serde_json::from_slice(&script.stdout).unwrap();
    let records = list["runs"].as_array().unwrap();
    assert_eq!(records.len(), 5, "{list}");
    for (state, count) in [
        ("finished", 1),
        ("incomplete", 1),
        ("running", 1),
        ("unreadable", 2),
    ] {
        assert_eq!(
            records.iter().filter(|e| e["state"] == state).count(),
            count,
            "{list}"
        );
    }
    assert!(
        records
            .iter()
            .any(|e| e["timestamp_source"] == "result_mtime")
    );
    for (selector, term) in [
        (&id[..8], "ambiguous"),
        ("zzzz", "ID"),
        (interrupted.to_str().unwrap(), "incomplete"),
        (unsupported.to_str().unwrap(), "44"),
    ] {
        let out = f
            .rift()
            .args(["runs", "show", selector, "--format", "json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(text.contains(term), "{text}");
    }
    drop(lock);
    let out = history(&f, &["runs", "list", "--limit", "2", "--format", "json"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["runs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let text = String::from_utf8(history(&f, &["runs", "list"]).stdout).unwrap();
    assert!(
        text.contains("result mtime") && !text.contains("running"),
        "{text}"
    );
}

#[test]
fn no_candidate_or_retained_gzip_cannot_be_mistaken_for_another_solution() {
    let mut f = Fixture::new();
    let gzip = f.temp.path().join("retained model.mps.gz");
    let data = Command::new("gzip")
        .arg("-nc")
        .arg(&f.model)
        .output()
        .unwrap();
    assert!(data.status.success());
    let original = f.model.clone();
    f.model = gzip;
    fs::write(&f.model, data.stdout).unwrap();
    let r = checked(
        f.solve("", 5., true, "json")
            .arg("--keep-input")
            .output()
            .unwrap(),
        0,
    );
    let id = r.session_id.to_string();
    let root = f.root();
    let retained = root.join("input/model.mps.gz");
    assert!(retained.is_file());
    history(&f, &["verify", retained.to_str().unwrap(), "--run", &id]);
    let mismatch = f
        .rift()
        .arg("verify")
        .arg(&original)
        .args(["--run", &id])
        .output()
        .unwrap();
    assert_eq!(mismatch.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("model_id"));
    let f = Fixture::new();
    let r = checked(f.solve("infeasible", 5., true, "json").output().unwrap(), 0);
    assert!(r.solution_hash.is_none());
    let none = f
        .rift()
        .arg("verify")
        .arg(&f.model)
        .args(["--run", &r.session_id.to_string()])
        .output()
        .unwrap();
    assert_eq!(none.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&none.stderr).contains("no checked solution"));
}

#[test]
fn storage_counts_regular_files_once_and_never_follows_links_or_reads_logins() {
    let f = Fixture::new();
    let root = f.temp.path();
    for path in [
        "runs",
        "source tree/target",
        "source tree/reports",
        "source tree/crates/rift",
        "codex",
        "source tree/lean/.lake",
        "source tree/dist",
        "dependencies",
    ] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    for (file, bytes) in [
        ("source tree/Cargo.toml", 0),
        ("runs/evidence", 17),
        ("source tree/target/item", 5),
        ("source tree/reports/summary", 32),
        ("source tree/lean/.lake/c", 2),
        ("source tree/dist/a", 3),
        ("codex/private", 64),
        ("dependencies/test", 11),
    ] {
        fs::write(root.join(file), vec![1; bytes]).unwrap();
    }
    fs::hard_link(root.join("runs/evidence"), root.join("runs/alias")).unwrap();
    symlink(root.join("codex"), root.join("source tree/reports/link")).unwrap();
    let out = history(
        &f,
        &["storage", "--format", "json", "--source", "source tree"],
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    for (id, bytes) in [
        ("build", 10),
        ("research", 32),
        ("runs", 17),
        ("downloads", 11),
    ] {
        let group = report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .unwrap();
        assert_eq!(group["bytes"], bytes, "{group}");
        if id == "research" {
            assert_eq!(group["skipped"], 1);
        }
    }
    assert_eq!(fs::read(root.join("codex/private")).unwrap(), vec![1; 64]);
    assert!(root.join("source tree/reports/link").is_symlink());
    // A checkout can also be configured as the profile directory.
    // Its lean/.lake then belongs to both scan roots.
    let out = f
        .rift()
        .env("RIFT_DATA_DIR", root.join("source tree"))
        .args(["storage", "--format", "json", "--source"])
        .arg(root.join("source tree"))
        .output()
        .unwrap();
    let overlapping: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        overlapping["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["bytes"].as_u64().unwrap())
            .sum::<u64>(),
        42
    );
}

#[test]
fn show_reads_adaptive_only_and_labels_unproved_comparisons() {
    let f = Fixture::new();
    let result = checked(
        f.solve("crash", 10., true, "json")
            .args(["--no-baseline", "--no-verify"])
            .env("RIFT_TEST_CODEX_SCENARIO", "direct_bound")
            .output()
            .unwrap(),
        0,
    );
    let id = result.session_id.to_string();
    for (language, warning) in [("en", "Unverified Agent report"), ("zh", "Agent 未证报告")] {
        let out = history(&f, &["runs", "list", "--language", language]);
        assert!(String::from_utf8(out.stdout).unwrap().contains(warning));
    }
    let show = history(&f, &["runs", "show", &id]);
    let text = String::from_utf8(show.stdout).unwrap();
    for term in [
        "--no-baseline",
        "--no-verify",
        "agent_reported",
        "Unverified",
        "Reported gap",
        "MIPLIB verified",
    ] {
        assert!(text.contains(term), "{text}");
    }
    let out = history(&f, &["runs", "show", &id, "--format", "json"]);
    assert_eq!(
        serde_json::from_slice::<SolveResult>(&out.stdout).unwrap(),
        result
    );
    let out = history(&f, &["verify", "input model.mps", "--run", &id]);
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["accepted"],
        true
    );
}

pub(super) fn check_lean_record(f: &Fixture, result: &SolveResult) {
    let id = result.session_id.to_string();
    let text =
        String::from_utf8(history(f, &["runs", "show", &id, "--language", "zh"]).stdout).unwrap();
    for item in [
        "绑定 #",
        "核验",
        "精确阈值",
        "求解器前提",
        "原生计算公理",
        "支持终止的声明 ID",
        result.proof.goal.as_ref().unwrap().target.as_ref().unwrap(),
    ] {
        assert!(text.contains(item), "{text}");
    }
    let raw = history(f, &["runs", "show", &id, "--format", "json"]);
    assert_eq!(
        serde_json::from_slice::<SolveResult>(&raw.stdout).unwrap(),
        *result
    );
}

#[test]
fn closing_a_read_only_pipe_is_quiet_and_preserves_the_record() {
    let f = Fixture::new();
    let id = result(&f);
    let original = fs::read(f.root().join("result.json")).unwrap();
    for args in [
        &["runs", "list"][..],
        &["runs", "list", "--format", "json"],
        &["runs", "show", &id],
        &["runs", "show", &id, "--format", "json"],
        &["verify", "input model.mps", "--run", &id],
        &["storage", "--format", "json"],
        &["start", "--plan", "--no-verify"],
        &["doctor", "--language", "zh"],
    ] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = f
            .rift()
            .current_dir(f.temp.path())
            .args(args)
            .stdout(writer)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.stderr.is_empty(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // A full output device must still fail. It is not a reader closing its end.
    #[cfg(target_os = "linux")]
    {
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let out = f
            .rift()
            .args(["runs", "show", &id, "--format", "json"])
            .stdout(full)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("os error 28")
        );
    }
    assert_eq!(fs::read(f.root().join("result.json")).unwrap(), original);
}
