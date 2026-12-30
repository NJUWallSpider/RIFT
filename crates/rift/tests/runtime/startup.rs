use super::*;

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
