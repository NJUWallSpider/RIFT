use super::*;

#[test]
fn cli_language_wins_over_configuration_and_locale() {
    for (flag, configured, locale, chinese) in [
        (Some("zh"), "en", "C", true),
        (Some("en"), "zh", "zh_CN.UTF-8", false),
        (None, "zh", "C", true),
        (None, "en", "zh_CN.UTF-8", false),
        (None, "auto", "zh_CN.UTF-8", true),
    ] {
        let f = Fixture::new();
        fs::write(
            f.temp.path().join("config.toml"),
            format!("[ui]\nlanguage='{configured}'\n"),
        )
        .unwrap();
        let mut command = f.rift();
        command
            .args(["start", "--no-tui", "--time-limit", "6"])
            .env("LC_ALL", locale)
            .env("RIFT_TEST_SCENARIO", "first")
            .env("RIFT_TEST_CODEX_SCENARIO", "await_stop");
        if let Some(flag) = flag {
            command.args(["--language", flag]);
        }
        let output = command.output().unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{err}");
        let text = String::from_utf8(output.stdout).unwrap();
        for label in if chinese {
            ["内置", "远端推理", "登录", "开始求解"]
        } else {
            [
                "bundled",
                "remote inference",
                "sign-in",
                "Starting the solve",
            ]
        } {
            assert!(err.contains(label), "{err}");
        }
        for label in if chinese {
            ["最佳可行解 4", "MIPLIB 已核验", "可用下界 4", "求解器报告"]
        } else {
            [
                "Primal 4",
                "MIPLIB verified",
                "Lower bound 4",
                "solver_reported",
            ]
        } {
            assert!(text.contains(label), "{text}");
        }
        for artifact in ["artifacts/solutions/best.sol", "result.json"] {
            assert!(
                text.contains(
                    f.root()
                        .canonicalize()
                        .unwrap()
                        .join(artifact)
                        .to_str()
                        .unwrap()
                ),
                "{text}"
            );
        }
    }
}

#[test]
fn chinese_preflight_errors_preserve_codes_and_clean_stdout() {
    let f = Fixture::new();
    let output = f
        .solve("", 5., true, "jsonl")
        .args(["--language", "zh"])
        .env("RIFT_TEST_CODEX_SCENARIO", "unauthenticated")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(
        err.contains("AUTH_REQUIRED") && err.contains("登录") && err.contains("rift login"),
        "{err}"
    );
    for action in ["solve", "start"] {
        let output = f
            .rift()
            .args([action, "absent.mps", "--language", "zh"])
            .output()
            .unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(err.contains("模型") && err.contains("absent.mps"), "{err}");
    }
    assert!(!f.temp.path().join("runs").exists());
}

#[test]
fn headless_download_prompt_uses_the_selected_language_before_creating_a_session() {
    let f = Fixture::new();
    for (language, approval) in [("zh", "确认下载"), ("en", "downloads need approval")] {
        for command in ["setup", "start"] {
            let output = f
                .rift()
                .args([command, "--language", language])
                .env_remove("RIFT_TEST_FIXTURES")
                .env_remove("RIFT_CODEX_PATH")
                .env_remove("RIFT_PYTHON")
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let err = String::from_utf8(output.stderr).unwrap();
            assert_eq!(output.status.code(), Some(1), "{err}");
            assert!(output.stdout.is_empty());
            assert!(err.contains(approval) && err.contains("--yes"), "{err}");
            assert!(!f.temp.path().join("runs").exists());
            assert!(!f.temp.path().join("dependencies").exists());
        }
    }
}

#[test]
fn comparison_and_time_limits_distinguish_feasibility_from_global_status() {
    let f = Fixture::new();
    let output = f
        .solve("limit", 8., true, "text")
        .args(["--no-verify", "--language", "zh"])
        .env("RIFT_TEST_CODEX_SCENARIO", "direct_bound")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success()
            && text.contains("未证报告")
            && text.contains("--no-verify")
            && text.contains("MIPLIB"),
        "{text}"
    );
    let f = Fixture::new();
    let output = f
        .solve("incumbent_hold", 4., true, "text")
        .args(["--language", "zh"])
        .env("RIFT_TEST_CODEX_SCENARIO", "open_gap")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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
    let f = Fixture::new();
    let output = f
        .solve("infeasible", 5., true, "text")
        .args(["--language", "zh"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("不可行") && !text.contains("尚未找到") && !text.contains("best.sol"),
        "{text}"
    );
}
