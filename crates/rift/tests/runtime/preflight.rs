use super::*;
use serde_json::Value;

#[test]
fn start_plan_uses_the_real_download_set_without_writing_or_signing_in() {
    let f = Fixture::new();
    let home = f.temp.path();
    let data = home.join("new profile");
    let trace = home.join("sign-in");
    let start = || {
        let mut command = f.rift();
        command
            .env_remove("RIFT_TEST_FIXTURES")
            .env_remove("RIFT_PYTHON")
            .env("RIFT_DATA_DIR", &data)
            .env("RIFT_TEST_CODEX_TRACE", &trace)
            .env("SSH_CONNECTION", "fixture")
            .arg("start")
            .arg(&f.model)
            .args(["--time-limit", "300", "--language", "zh"]);
        command
    };
    let plan = start().args(["--plan", "--yes"]).output().unwrap();
    let text = String::from_utf8(plan.stdout).unwrap();
    assert!(
        plan.status.success(),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    for label in [
        "input model.mps",
        "300",
        "0.01%",
        "远端推理",
        "额度",
        "工具联网",
        "Adaptive",
        "Observer",
        "登录",
        "--device-auth",
        "结果目录",
        "Lean",
        "Mathlib",
        "时间",
        "模型",
        "HiGHS",
        "线程",
    ] {
        assert!(text.contains(label), "{text}");
    }
    #[cfg(target_os = "macos")]
    assert!(text.contains("不强制限制 CPU 或内存"), "{text}");
    assert!(!data.exists() && !trace.exists());
    let actual = start().stdin(Stdio::null()).output().unwrap();
    assert_eq!(actual.status.code(), Some(1));
    let err = String::from_utf8(actual.stderr).unwrap();
    let planned = text
        .lines()
        .find_map(|s| s.strip_prefix("将下载 · "))
        .unwrap();
    assert!(
        !planned.is_empty() && err.contains(planned),
        "plan {planned}\nactual {err}"
    );
    assert!(!data.exists() && !trace.exists());
    let comparison = start()
        .args(["--plan", "--no-verify", "--no-baseline"])
        .output()
        .unwrap();
    let text = String::from_utf8(comparison.stdout).unwrap();
    let downloads = text
        .lines()
        .find_map(|s| s.strip_prefix("将下载 · "))
        .unwrap();
    assert!(
        !downloads.contains("Lean")
            && !downloads.contains("elan")
            && !downloads.contains("Mathlib"),
        "{text}"
    );
    assert!(text.contains("--no-baseline") && text.contains("--no-verify"));
    assert!(!data.exists() && !trace.exists());
}

#[test]
fn doctor_strict_reports_required_and_optional_failures_without_creating_a_profile() {
    let f = Fixture::new();
    let data = f.temp.path().join("cold");
    let doctor = || {
        let mut command = f.rift();
        command
            .arg("doctor")
            .env_remove("RIFT_TEST_FIXTURES")
            .env_remove("RIFT_PYTHON")
            .env("RIFT_DATA_DIR", &data)
            .env("RIFT_CODEX_PATH", data.join("missing"))
            .env("RIFT_LEAN_PREFIX", data.join("absent toolchain"));
        command
    };
    let out = doctor()
        .args(["--format", "json", "--strict"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["ready"], false);
    assert_eq!(doc["schema_version"], 1);
    let check = |id: &str| {
        doc["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .unwrap()
    };
    for id in [
        "codex",
        "authentication",
        "python",
        "lean",
        "checker",
        "worker.highs",
    ] {
        assert_eq!(check(id)["required"], true, "{id}");
    }
    for id in ["exporter", "mathlib", "lean.library"] {
        assert_eq!(check(id)["status"], "unavailable");
    }
    assert_eq!(check("worker.gurobi")["required"], false);
    assert_eq!(check("worker.copt")["required"], false);
    assert!(
        check("authentication")["remedy"]
            .as_str()
            .unwrap()
            .contains("rift login")
    );
    assert!(
        check("lean")["remedy"]
            .as_str()
            .unwrap()
            .contains("rift setup")
    );
    let out = doctor().args(["--language", "zh"]).output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.starts_with("尚未就绪")
            && text.contains("必须修复")
            && text.contains("按需安装")
            && text.contains("无法使用 Codex CLI")
            && text.contains("共享 Python 环境不可用")
            && text.contains("RIFT 证明库未就绪")
            && text.contains("rift setup"),
        "{text}"
    );
    assert!(!data.exists());
}

#[test]
fn doctor_uses_the_configured_policy_and_explains_invalid_config() {
    let f = Fixture::new();
    let path = f.temp.path().join("config.toml");
    fs::write(
        &path,
        "[solver]\nno_verify=true\nno_baseline=true\nbackend='gurobi'\n[observer]\nenabled=false\n",
    )
    .unwrap();
    let out = f
        .rift()
        .args(["doctor", "--format", "json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    for check in report["checks"].as_array().unwrap() {
        if matches!(
            check["id"].as_str(),
            Some("worker.gurobi" | "worker.highs" | "lean")
        ) {
            assert_eq!(check["required"], false, "{check}");
        }
    }
    fs::write(&path, "[solver]\ntime_limit=-1\n").unwrap();
    let out = f
        .rift()
        .args(["doctor", "--format", "json", "--strict"])
        .output()
        .unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(!doc["ready"].as_bool().unwrap());
    assert!(
        doc["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "config" && e["status"] == "invalid")
    );
}

#[test]
fn bundled_preview_honors_config_and_keeps_the_profile_empty() {
    let f = Fixture::new();
    let data = f.temp.path().join("empty");
    fs::create_dir(&data).unwrap();
    fs::write(f.temp.path().join("config.toml"),"[solver]\nno_verify=true\nno_baseline=true\ntime_limit=600\nrelative_gap=0.0025\n[observer]\nenabled=false\n[adaptive]\nbackends='cp-sat'\n").unwrap();
    let out = f
        .rift()
        .env("RIFT_DATA_DIR", &data)
        .env_remove("RIFT_TEST_FIXTURES")
        .env_remove("RIFT_CODEX_PATH")
        .env("WSL_DISTRO_NAME", "Ubuntu")
        .args(["start", "--plan", "--language", "en"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8(out.stdout).unwrap();
    for label in [
        "first.mps",
        "600 s",
        "0.25%",
        "objective 4",
        "--no-verify",
        "--no-baseline",
        "Observer · off",
        "cp-sat",
        "--device-auth",
        "Codex CLI",
    ] {
        assert!(s.contains(label), "{s}");
    }
    assert!(!s.contains("HiGHS") && !s.contains("Mathlib"), "{s}");
    assert_eq!(fs::read_dir(data).unwrap().count(), 0);
}

#[test]
fn doctor_reports_when_the_requested_limits_cannot_be_enforced() {
    let f = Fixture::new();
    fs::write(
        f.temp.path().join("config.toml"),
        "[resources]\nmemory_limit_mib=1024\n",
    )
    .unwrap();
    let out = f
        .rift()
        .env("RIFT_CGROUP_ROOT", f.temp.path())
        .args(["doctor", "--strict", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["checks"].as_array().unwrap().iter().any(|e| e["id"]
            .as_str()
            .unwrap()
            .starts_with("resources.")
            && e["required"] == true
            && e["status"] == "unavailable"),
        "{report}"
    );
}
