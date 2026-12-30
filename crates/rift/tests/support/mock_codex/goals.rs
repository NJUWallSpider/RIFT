//! Adaptive goal validation and scripted worker interactions.
use super::*;

pub(super) fn direct(
    output: &mut impl Write,
    report: &str,
    params: &Value,
    prompt: &str,
    cwd: &Path,
    environment: &toml::Table,
) -> Result<()> {
    let status = params["status"].as_str().context("goal status")?;
    let goal = params["objective"].as_str().context("goal")?;
    ensure!(
        status == "active"
            && params["origin"] == "user"
            && prompt.contains("rift report bound")
            && goal.contains("does not require formal verification")
            && !prompt.contains("rift proof")
            && !prompt.contains("rift model bind"),
        "wrong no-verify protocol"
    );
    let context = extract_fenced_json(&std::fs::read_to_string(
        cwd.join("../../input/context.md"),
    )?)?;
    ensure!(
        context["no_verify"] == true
            && ["binding", "finish", "lean_api"]
                .iter()
                .all(|key| context.get(key).is_none())
            && !environment.contains_key("RIFT_API")
            && environment.contains_key("RIFT_SOURCE")
            && environment.contains_key("RIFT_SOLVER_THREADS"),
        "wrong no-verify context: {context}"
    );
    goal_turn(output, "turn-1", "inProgress")?;
    let cli = Path::new("rift");
    wait_for_status(environment, |s| {
        s["no_verify"] == true && s["proof"]["status"] == "idle"
    })?;
    if report == "bound" {
        let response = command(cli, environment)
            .args(["proof", "finish", "./olean"])
            .output()?;
        ensure!(
            !response.status.success()
                && String::from_utf8_lossy(&response.stderr).contains("--no-verify")
        );
        let response = command(cli, environment)
            .args([
                "model",
                "bind",
                "--module",
                "BaseModel",
                "--decl",
                "baseModel",
            ])
            .output()?;
        ensure!(
            !response.status.success()
                && String::from_utf8_lossy(&response.stderr).contains("--no-verify")
        );
        std::fs::write("bad.sol", b"=obj= 1\nx 1\n")?;
        run_report(cli, environment, &["report", "solution", "bad.sol"], false)?;
        std::fs::write("valid.sol", b"=obj= 4\nx 4\n")?;
        run_report(cli, environment, &["report", "solution", "valid.sol"], true)?;
        run_report(
            cli,
            environment,
            &["report", "bound", "--value", "3.9999"],
            true,
        )?;
    } else {
        run_report(cli, environment, &["report", report], true)?;
    }
    Ok(())
}

pub(super) fn context(
    params: &Value,
    prompt: &str,
    cwd: &Path,
    environment: &toml::Table,
) -> Result<PathBuf> {
    let status = params["status"].as_str().context("goal status")?;
    ensure!(
        status == "active"
            && params["origin"] == "user"
            && params["objective"]
                .as_str()
                .is_some_and(|goal| goal.contains("rift proof finish")
                    && goal.contains("rift model bind")
                    && goal.contains("Replay"))
            && params.get("tokenBudget").is_none(),
        "unexpected goal request: {params}"
    );
    ensure!(
        prompt.contains("rift proof finish") && !prompt.contains("rift finish"),
        "wrong completion command"
    );
    ensure!(
        environment["RIFT_AGENT"].as_str() == Some("adaptive")
            && prompt.contains("rift proof finish ./olean")
            && prompt.contains("RIFT.Goal")
            && prompt.contains("rift model bind --module BaseModel --decl baseModel")
            && prompt.contains("binding.status")
            && prompt.contains("passed")
            && ["solution", "bound", "infeasible", "unbounded", "retract"]
                .iter()
                .all(|cmd| prompt.matches(&format!("rift report {cmd}")).count() == 1)
            && !include_str!("../../../../../lean/agent/README.md").contains("rift report ")
            && ["native_decide", "decide +native", "bv_decide"]
                .iter()
                .all(|s| prompt.contains(s))
            && ["sorry", "admit", "sorryAx", "custom axioms"]
                .iter()
                .all(|s| prompt.contains(s)
                    && params["objective"].as_str().is_some_and(|g| g.contains(s)))
            && !prompt.contains("rift solve finish"),
        "wrong agent protocol"
    );
    let (template, context) = ("adaptive.md", "context.md");
    let context_path = cwd.join("../../input").join(context).canonicalize()?;
    let template = std::fs::read_to_string(cwd.join("..").join(template))?;
    ensure!(
        template.contains("{{context_path}}")
            && prompt == template.replace("{{context_path}}", &context_path.to_string_lossy())
            && !prompt.contains("Autonomous Solving")
            && !prompt.contains("rift report method"),
        "expected only the current agent instructions and its context path"
    );
    Ok(context_path)
}

pub(super) fn begin(
    output: &mut impl Write,
    scenario: &str,
    cwd: &Path,
    context_path: PathBuf,
    environment: &toml::Table,
) -> Result<(Option<&'static str>, Option<PathBuf>)> {
    let mut report = None;
    goal_turn(output, "turn-1", "inProgress")?;
    let mut adaptive_turn = Some("turn-1");
    let cli = Path::new("rift");
    if scenario.starts_with("blocked_") {
        if scenario == "blocked_progress" {
            wait_for_status(environment, |s| s["baseline"]["dual"].is_object())?;
            std::fs::write("before.sol", b"=obj= 6\nx 6\n")?;
            run_report(
                cli,
                environment,
                &["report", "solution", "before.sol"],
                true,
            )?;
        }
        for _ in 0..150 {
            send(
                output,
                json!({"method":"item/commandExecution/outputDelta","params":{"delta":"output"}}),
            )?;
        }
        blocked_turn(output, environment, "turn-1", 1)?;
        adaptive_turn = None;
    } else if scenario == "solo_bound" {
        std::fs::write("valid.sol", b"=obj= 4\nx 4\n")?;
        run_report(cli, environment, &["report", "solution", "valid.sol"], true)?;
        wait_for_primal(cli, environment)?;
        run_report(cli, environment, &["report", "bound", "--value", "4"], true)?;
    } else if scenario == "no_goal" || scenario == "open_gap" {
        if scenario == "open_gap" {
            wait_for_primal(cli, environment)?;
            run_report(
                cli,
                environment,
                &["report", "bound", "--value", "3.2"],
                true,
            )?;
        }
        let response = command(cli, environment)
            .args(["proof", "finish", "./olean"])
            .output()?;
        ensure!(
            !response.status.success()
                && String::from_utf8_lossy(&response.stderr).contains("no_active_goal"),
            "missing no_active_goal diagnostic"
        );
        std::fs::write("no-goal-rejected", "")?;
    } else if matches!(scenario, "binding_progress" | "binding_real") {
        lean::bind(cli, environment, scenario == "binding_real")?;
    } else if matches!(scenario, "replay_real" | "solver_real") {
        lean::start_replay(cli, environment)?;
    } else if scenario == "inject" {
        wait_for_primal(cli, environment)?;
        for value in [3, 9, 6, 6, 7, 4] {
            std::fs::write(
                cwd.join("candidate.sol"),
                format!("=obj= {value}.000001\nx {value}\n"),
            )?;
            run_report(
                cli,
                environment,
                &["report", "solution", "candidate.sol"],
                value >= 4,
            )?;
            if value == 6 {
                wait_for_status(environment, |s| !s["baseline"]["dual"].is_null())?;
            }
        }
    } else if matches!(scenario, "cooperate" | "steer" | "unbounded") {
        if scenario == "cooperate" {
            goal_turn(output, "turn-1", "completed")?;
            goal_turn(output, "turn-2", "inProgress")?;
            adaptive_turn = Some("turn-2");
        }
        let turn = adaptive_turn.unwrap();
        let context_md = std::fs::read_to_string(&context_path)
            .with_context(|| format!("read {}", context_path.display()))?;
        let context = extract_fenced_json(&context_md)?;
        ensure!(
            context_md.contains("$RIFT_SOLVER_THREADS") && context["relative_gap"].is_number(),
            "missing solver thread allocation or relative gap in Adaptive context"
        );
        for forbidden in [
            "schema_version",
            "cpu_threads",
            "time_limit_ms",
            "remaining_seconds",
            "remaining_ms",
        ] {
            ensure!(
                context.get(forbidden).is_none(),
                "unexpected adaptive context field {forbidden}"
            );
        }
        let root = cwd
            .parent()
            .and_then(Path::parent)
            .and_then(Path::to_str)
            .context("session directory")?;
        ensure!(
            context["workspace"] == "."
                && context["lean_api"] == "../../tools/api/README.md"
                && Path::new(environment["RIFT_API"].as_str().context("RIFT_API")?)
                    .join("README.md")
                    .is_file()
                && context["model"]["path"] == "../../input/model.mps"
                && context["baseline"]["log_path"] == "../../input/baseline.log"
                && context["status"]["snapshot_path"] == "../../input/status.json"
                && !context_md.contains(root),
            "expected workspace-relative paths in context.md"
        );
        let python = &context["python_environment"];
        let tools = context["allowed_tools"]
            .as_array()
            .context("allowed tools")?;
        ensure!(
            python["python"]
                == environment["RIFT_PYTHON"]
                    .as_str()
                    .context("prepared Python")?
                && python["uv"] == "../../tools/bin/uv"
                && python["packages"].is_object()
                && tools.iter().all(|tool| tool.as_str().is_some_and(|name| {
                    !name.contains('/')
                        && !name.starts_with("python:")
                        && !matches!(name, "rift" | "python" | "uv" | "highs")
                }))
                && context.get("wheelhouse_path").is_none(),
            "expected the prepared Python environment in context.md"
        );
        ensure!(
            context["status"]["command"] == json!(["rift", "status", "--json"])
                && context["report"]["command_prefix"] == json!(["rift", "report"]),
            "expected PATH-based Controller commands"
        );
        let path = PathBuf::from(
            context["report"]["command_prefix"][0]
                .as_str()
                .context("report command")?,
        );
        report = Some(path.clone());
        send(
            output,
            json!({"method":"thread/tokenUsage/updated","params":{
                "threadId":"test-thread", "turnId":turn,
                "tokenUsage":{"total":{"inputTokens":21,"cachedInputTokens":0,"outputTokens":13,"reasoningOutputTokens":2}},
            }}),
        )?;
        if scenario == "cooperate" {
            let solution_path = cwd.join("agent-solution.sol");
            std::fs::write(&solution_path, b"=obj= 4\nx 4\n")?;
            run_report(
                &path,
                environment,
                &["report", "solution", "agent-solution.sol"],
                true,
            )?;
        } else if scenario == "unbounded" {
            run_report(&path, environment, &["report", "unbounded"], true)?;
        } else {
            wait_for_primal(&path, environment)?;
            run_report(
                &path,
                environment,
                &["report", "bound", "--value", "99"],
                false,
            )?;
        }
        if scenario == "steer" {
            goal_turn(output, "turn-1", "completed")?;
            goal_turn(output, "turn-2", "inProgress")?;
            adaptive_turn = Some("turn-2");
        }
    } else if scenario != "await_stop" {
        if scenario == "completed" {
            goal_status(output, "other", Some("turn-1"), "blocked")?;
            for status in [
                "active",
                "paused",
                "usageLimited",
                "budgetLimited",
                "complete",
            ] {
                goal_status(output, "test-thread", Some("turn-1"), status)?;
            }
        }
        let status = if scenario == "turn_failure" {
            "failed"
        } else {
            "completed"
        };
        goal_turn(output, "turn-1", status)?;
        adaptive_turn = None;
    }
    Ok((adaptive_turn, report))
}
