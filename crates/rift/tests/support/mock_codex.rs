use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let scenario = std::env::var("RIFT_TEST_CODEX_SCENARIO").unwrap_or_default();
    if args.iter().any(|arg| arg == "--version") {
        println!("codex-cli {}", rift_core::dependencies::version("codex"));
        return Ok(());
    }
    let mut trace = std::env::var_os("RIFT_TEST_CODEX_TRACE")
        .map(|path| OpenOptions::new().append(true).create(true).open(path))
        .transpose()?;
    if let Some(index) = args.iter().position(|arg| arg == "login") {
        let options = &args[index + 1..];
        if let Some(trace) = &mut trace {
            writeln!(trace, "{}", args[index..].join(" "))?;
        }
        if options == ["status"] && scenario == "unauthenticated" {
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|arg| arg == "logout") {
        return Ok(());
    }
    let overrides = args
        .iter()
        .find_map(|arg| arg.strip_prefix("shell_environment_policy="))
        .context("missing mock shell environment")?;
    let toml: toml::Table = format!("policy={overrides}").parse()?;
    let environment = toml["policy"]
        .get("set")
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default();
    if scenario == "split_threads" {
        for name in [
            "RIFT_SOLVER_THREADS",
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
            "MKL_NUM_THREADS",
            "NUMEXPR_NUM_THREADS",
            "NUMBA_NUM_THREADS",
            "VECLIB_MAXIMUM_THREADS",
        ] {
            ensure!(
                environment.get(name).and_then(toml::Value::as_str) == Some("6"),
                "wrong {name}"
            );
        }
        return serve("direct_bound".into(), environment, trace);
    }
    serve(scenario, environment, trace)
}

fn serve(
    scenario: String,
    environment: toml::Table,
    mut trace: Option<std::fs::File>,
) -> Result<()> {
    let mut output = io::stdout().lock();
    let mut turns = 0;
    let cwd = std::env::current_dir()?;
    let observer = !environment.contains_key("RIFT_REPORT_SOCKET")
        && !environment.contains_key("RIFT_REPORT_MAILBOX");
    let mut report: Option<PathBuf> = None;
    let mut adaptive_instructions = None;
    let mut adaptive_turn = None;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let Some(method) = request["method"].as_str() else {
            continue;
        };
        if let Some(trace) = &mut trace {
            trace.write_all(format!("{method}\n").as_bytes())?;
        }
        let id = request["id"].clone();
        let params = &request["params"];
        match method {
            "initialize" => send(
                &mut output,
                json!({"id":id,"result":{"userAgent":"rift-test"}}),
            )?,
            "initialized" => {}
            "command/exec" if observer => {
                ensure!(
                    params["permissionProfile"] == "rift-observer"
                        && params["command"][0] == "/usr/bin/tail",
                    "observer must read log excerpts in its own sandbox"
                );
                let path = params["command"][3].as_str().context("observer log path")?;
                let text = if path.ends_with("/baseline.log") {
                    "Baseline log fixture"
                } else if path.ends_with("/adaptive/transcript.jsonl") {
                    "Adaptive log fixture"
                } else {
                    anyhow::bail!("unexpected observer log path {path}");
                };
                send(
                    &mut output,
                    json!({"id":id,"result":{"exitCode":0,"stdout":text,"stderr":""}}),
                )?;
            }
            "command/exec" => send(
                &mut output,
                json!({"id":id,"result":{"exitCode":0,"stdout":"","stderr":""}}),
            )?,
            "experimentalFeature/list" if observer => {
                let data: Vec<_> = [
                    "apps",
                    "plugins",
                    "goals",
                    "hooks",
                    "multi_agent",
                    "multi_agent_v2",
                    "code_mode",
                    "js_repl",
                    "memories",
                    "shell_snapshot",
                ]
                .into_iter()
                .map(|name| json!({"name":name,"enabled":false}))
                .chain([
                    json!({"name":"shell_tool","enabled":true}),
                    json!({"name":"unified_exec","enabled":true}),
                ])
                .collect();
                send(
                    &mut output,
                    json!({"id":id,"result":{"data":data,"nextCursor":null}}),
                )?;
            }
            "thread/start" => {
                if observer && scenario == "observer_error" {
                    std::process::exit(9);
                }
                if observer {
                    ensure!(
                        params["dynamicTools"] == json!([]),
                        "observer thread has dynamic tools"
                    );
                } else {
                    adaptive_instructions = Some(
                        params["developerInstructions"]
                            .as_str()
                            .context("Adaptive instructions")?
                            .to_owned(),
                    );
                    ensure!(
                        params["permissions"] == "rift-session",
                        "Adaptive permissions"
                    );
                    ensure!(
                        params["config"]["model_reasoning_effort"].is_string(),
                        "Adaptive effort"
                    );
                }
                let model = if observer {
                    "fixture-observer-mini"
                } else {
                    "fixture-model"
                };
                send(
                    &mut output,
                    json!({"id":id,"result":{"thread":{"id":"test-thread"},"model":model}}),
                )?;
            }
            "turn/start" => {
                ensure!(observer, "Adaptive turns must be started by Codex Goal");
                turns += 1;
                let turn = format!("turn-{turns}");
                send(&mut output, json!({"id":id,"result":{"turn":{"id":turn}}}))?;
                ensure!(
                    params["permissions"] == "rift-observer",
                    "observer must have a separate profile"
                );
                let prompt = params["input"][0]["text"]
                    .as_str()
                    .context("observer prompt")?;
                if turns == 1 {
                    ensure!(
                        (prompt.contains("RIFT · Solving Observer")
                            || prompt.contains("RIFT · 求解观察者")),
                        "first observer turn must include observer.md"
                    );
                } else {
                    ensure!(
                        !(prompt.contains("RIFT · Solving Observer")
                            || prompt.contains("RIFT · 求解观察者")),
                        "subsequent observer turns should only send observer-update.md"
                    );
                }
                let update_json = extract_fenced_json(prompt)?;
                let readable = &update_json["readable_paths"];
                ensure!(
                    readable["baseline_log"].is_string()
                        && readable["adaptive_workspace"].is_string()
                        && readable["adaptive_transcript"].is_string()
                        && readable["bindings"]
                            .as_str()
                            .is_some_and(|p| p.ends_with("/bindings"))
                        && readable.get("proof_workspace").is_none()
                        && readable["events"].is_string()
                        && readable["status"].is_string(),
                    "observer update missing readable_paths: {update_json}"
                );
                let excerpts = &update_json["log_excerpts"];
                ensure!(
                    excerpts["baseline_log"]["text"] == "Baseline log fixture"
                        && excerpts["adaptive_transcript"]["text"] == "Adaptive log fixture"
                        && excerpts.get("proof_transcript").is_none()
                        && prompt.contains("snapshot.binding"),
                    "observer update missing log excerpts: {update_json}"
                );
                if scenario != "observer_silent" {
                    let message = if scenario == "binding_progress"
                        && update_json["snapshot"]["binding"]["revision"] == 2
                        && update_json["snapshot"]["binding"]["status"] == "failed"
                    {
                        ensure!(
                            update_json["snapshot"]["proof_finished_ms"].is_null(),
                            "binding triggered proof finish"
                        );
                        "The second model binding failed."
                    } else {
                        "Observed solver progress."
                    };
                    send(
                        &mut output,
                        json!({"method":"item/completed","params":{
                            "threadId":"test-thread","item":{"type":"agentMessage","text":message}
                        }}),
                    )?;
                }
                send(
                    &mut output,
                    json!({"method":"thread/tokenUsage/updated","params":{
                        "threadId":"test-thread","turnId":turn,"tokenUsage":{
                            "total":{"inputTokens":9,"cachedInputTokens":0,"outputTokens":4,"reasoningOutputTokens":1}
                        }
                    }}),
                )?;
                send(
                    &mut output,
                    json!({"method":"turn/completed","params":{
                        "threadId":"test-thread","turn":{"id":turn,"status":"completed"}
                    }}),
                )?;
            }
            "thread/goal/get" if scenario.starts_with("blocked_") => {
                ensure!(adaptive_turn.is_none(), "recovery interrupted a live turn");
                let status = if scenario == "blocked_limited" {
                    "usageLimited"
                } else {
                    "blocked"
                };
                send(
                    &mut output,
                    json!({"id":id, "result":{"goal":{
                        "threadId":"test-thread", "status":status
                    }}}),
                )?;
            }
            "thread/goal/set" => {
                ensure!(
                    !observer && params["threadId"] == "test-thread",
                    "unexpected goal thread"
                );
                let status = params["status"].as_str().context("goal status")?;
                send(
                    &mut output,
                    json!({"id":id,"result":{"goal":{
                        "threadId":"test-thread","status":status,"tokenBudget":null
                    }}}),
                )?;
                if status == "paused" {
                    ensure!(params["origin"] == "automatic", "goal pause origin");
                    if scenario.starts_with("blocked_") {
                        goal_status(&mut output, "test-thread", None, "paused")?;
                    }
                    continue;
                }
                if let Some(report) = scenario.strip_prefix("direct_") {
                    let prompt = adaptive_instructions.as_deref().context("agent prompt")?;
                    let goal = params["objective"].as_str().context("goal")?;
                    ensure!(
                        status == "active"
                            && params["origin"] == "user"
                            && prompt.contains("rift report bound")
                            && goal.contains("无需形式化验证")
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
                    goal_turn(&mut output, "turn-1", "inProgress")?;
                    adaptive_turn = Some("turn-1");
                    let cli = Path::new("rift");
                    wait_for_status(&environment, |s| {
                        s["no_verify"] == true && s["proof"]["status"] == "idle"
                    })?;
                    if report == "bound" {
                        let response = command(cli, &environment)
                            .args(["proof", "finish", "./olean"])
                            .output()?;
                        ensure!(
                            !response.status.success()
                                && String::from_utf8_lossy(&response.stderr)
                                    .contains("--no-verify")
                        );
                        let response = command(cli, &environment)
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
                                && String::from_utf8_lossy(&response.stderr)
                                    .contains("--no-verify")
                        );
                        std::fs::write("bad.sol", b"=obj= 1\nx 1\n")?;
                        run_report(cli, &environment, &["report", "solution", "bad.sol"], false)?;
                        std::fs::write("valid.sol", b"=obj= 4\nx 4\n")?;
                        run_report(
                            cli,
                            &environment,
                            &["report", "solution", "valid.sol"],
                            true,
                        )?;
                        run_report(
                            cli,
                            &environment,
                            &["report", "bound", "--value", "3.9999"],
                            true,
                        )?;
                    } else {
                        run_report(cli, &environment, &["report", report], true)?;
                    }
                    continue;
                }
                if scenario.starts_with("blocked_") && params["origin"] == "automatic" {
                    ensure!(status == "active" && params.get("objective").is_none());
                    ensure!(adaptive_turn.is_none() && turns < 2);
                    turns += 1;
                    let turn = if turns == 1 { "turn-2" } else { "turn-3" };
                    goal_status(&mut output, "test-thread", None, "active")?;
                    goal_turn(&mut output, turn, "inProgress")?;
                    adaptive_turn = Some(turn);
                    // Delayed notice from the prior turn must not start a second retry.
                    goal_status(&mut output, "test-thread", Some("turn-1"), "blocked")?;
                    continue;
                }
                let prompt = adaptive_instructions.as_deref().context("agent prompt")?;
                if scenario == "solver_plain" {
                    let goal = params["objective"].as_str().context("missing goal")?;
                    ensure!(
                        status == "active"
                            && params["origin"] == "user"
                            && goal.contains("SparseGoal baseModel")
                            && goal.contains("rift proof finish")
                            && !goal.contains("rift model bind")
                            && prompt.contains("FixedBase.feasible")
                            && prompt.contains("FixedBase.objective")
                            && prompt.contains("translated")
                            && !prompt.contains("rift model bind --module"),
                        "wrong solver-only instructions"
                    );
                } else {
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
                            && prompt
                                .contains("rift model bind --module BaseModel --decl baseModel")
                            && prompt.contains("binding.status")
                            && prompt.contains("passed")
                            && ["solution", "bound", "infeasible", "unbounded", "retract"]
                                .iter()
                                .all(|cmd| prompt.matches(&format!("rift report {cmd}")).count()
                                    == 1)
                            && !include_str!("../../../../lean/agent/README.md")
                                .contains("rift report ")
                            && ["native_decide", "decide +native", "bv_decide"]
                                .iter()
                                .all(|s| prompt.contains(s))
                            && ["sorry", "admit", "sorryAx", "自设公理"]
                                .iter()
                                .all(|s| prompt.contains(s)
                                    && params["objective"].as_str().is_some_and(|g| g.contains(s)))
                            && !prompt.contains("rift solve finish"),
                        "wrong agent protocol"
                    );
                }
                let (template, context) = ("adaptive.md", "context.md");
                let context_path = cwd.join("../../input").join(context).canonicalize()?;
                let template = std::fs::read_to_string(cwd.join("..").join(template))?;
                ensure!(
                    template.contains("{{context_path}}")
                        && prompt
                            == template
                                .replace("{{context_path}}", &context_path.to_string_lossy())
                        && !prompt.contains("Autonomous Solving")
                        && !prompt.contains("rift report method"),
                    "expected only the current agent instructions and its context path"
                );
                if scenario == "disconnect" {
                    return Ok(());
                }
                goal_turn(&mut output, "turn-1", "inProgress")?;
                adaptive_turn = Some("turn-1");
                let cli = Path::new("rift");
                if scenario.starts_with("blocked_") {
                    if scenario == "blocked_progress" {
                        wait_for_status(&environment, |s| s["baseline"]["dual"].is_object())?;
                        std::fs::write("before.sol", b"=obj= 6\nx 6\n")?;
                        run_report(
                            cli,
                            &environment,
                            &["report", "solution", "before.sol"],
                            true,
                        )?;
                    }
                    for _ in 0..150 {
                        send(
                            &mut output,
                            json!({"method":"item/commandExecution/outputDelta","params":{"delta":"output"}}),
                        )?;
                    }
                    blocked_turn(&mut output, &environment, "turn-1", 1)?;
                    adaptive_turn = None;
                } else if scenario == "no_goal" || scenario == "open_gap" {
                    if scenario == "open_gap" {
                        wait_for_primal(cli, &environment)?;
                        run_report(
                            cli,
                            &environment,
                            &["report", "bound", "--value", "3.2"],
                            true,
                        )?;
                    }
                    let response = command(cli, &environment)
                        .args(["proof", "finish", "./olean"])
                        .output()?;
                    ensure!(
                        !response.status.success()
                            && String::from_utf8_lossy(&response.stderr).contains("no_active_goal"),
                        "missing no_active_goal diagnostic"
                    );
                    std::fs::write("no-goal-rejected", "")?;
                } else if matches!(scenario.as_str(), "binding_progress" | "binding_real") {
                    let real = scenario == "binding_real";
                    std::fs::create_dir("Data")?;
                    let source = model_source();
                    std::fs::write("BaseModel.olean", "untrusted object must be ignored")?;
                    for revision in 1..=2 {
                        std::fs::write(
                            "Data/Parameters.lean",
                            format!("def xName := \"X\"\n-- revision {revision}\n"),
                        )?;
                        let submitted = if revision == 1 {
                            source.replace(".finite 3", ".finite 2")
                        } else {
                            source.clone()
                        };
                        std::fs::write("BaseModel.lean", submitted)?;
                        let out = command(cli, &environment).args(BIND).output()?;
                        ensure!(
                            out.status.success(),
                            "model bind: {}",
                            String::from_utf8_lossy(&out.stderr)
                        );
                        let reply: Value = serde_json::from_slice(&out.stdout)?;
                        ensure!(
                            reply["accepted"] == true && reply["binding_revision"] == revision,
                            "invalid binding reply {reply}"
                        );
                        std::fs::write("BaseModel.lean", "this is no longer valid Lean")?;
                        let expected = if real && revision == 2 {
                            "passed"
                        } else {
                            "failed"
                        };
                        wait_for_state(
                            &environment,
                            Duration::from_secs(if real { 120 } else { 4 }),
                            |s| {
                                s["binding"]["revision"] == revision
                                    && s["binding"]["status"] == expected
                            },
                        )?;
                    }
                    if real {
                        start_replay(cli, &environment)?;
                    }
                } else if scenario == "solver_plain" {
                    std::fs::write("candidate.sol", "=obj= 0\nX 1\n")?;
                    run_report(
                        cli,
                        &environment,
                        &["report", "solution", "candidate.sol"],
                        true,
                    )?;
                    run_report(
                        cli,
                        &environment,
                        &["report", "bound", "--value", "0"],
                        true,
                    )?;
                } else if matches!(scenario.as_str(), "replay_real" | "solver_real") {
                    start_replay(cli, &environment)?;
                } else if scenario == "inject" {
                    wait_for_primal(cli, &environment)?;
                    for value in [3, 9, 6, 6, 7, 4] {
                        std::fs::write(
                            cwd.join("candidate.sol"),
                            format!("=obj= {value}.000001\nx {value}\n"),
                        )?;
                        run_report(
                            cli,
                            &environment,
                            &["report", "solution", "candidate.sol"],
                            value >= 4,
                        )?;
                        if value == 6 {
                            wait_for_status(&environment, |s| !s["baseline"]["dual"].is_null())?;
                        }
                    }
                } else if matches!(scenario.as_str(), "cooperate" | "steer" | "unbounded") {
                    if scenario == "cooperate" {
                        goal_turn(&mut output, "turn-1", "completed")?;
                        goal_turn(&mut output, "turn-2", "inProgress")?;
                        adaptive_turn = Some("turn-2");
                    }
                    let turn = adaptive_turn.unwrap();
                    let context_md = std::fs::read_to_string(&context_path)
                        .with_context(|| format!("read {}", context_path.display()))?;
                    let context = extract_fenced_json(&context_md)?;
                    ensure!(
                        context_md.contains("$RIFT_SOLVER_THREADS")
                            && context["relative_gap"].is_number(),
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
                        &mut output,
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
                            &environment,
                            &["report", "solution", "agent-solution.sol"],
                            true,
                        )?;
                    } else if scenario == "unbounded" {
                        run_report(&path, &environment, &["report", "unbounded"], true)?;
                    } else {
                        wait_for_primal(&path, &environment)?;
                        run_report(
                            &path,
                            &environment,
                            &["report", "bound", "--value", "99"],
                            false,
                        )?;
                    }
                    if scenario == "steer" {
                        goal_turn(&mut output, "turn-1", "completed")?;
                        goal_turn(&mut output, "turn-2", "inProgress")?;
                        adaptive_turn = Some("turn-2");
                    }
                } else if scenario != "await_stop" {
                    if scenario == "completed" {
                        goal_status(&mut output, "other", Some("turn-1"), "blocked")?;
                        for status in [
                            "active",
                            "paused",
                            "usageLimited",
                            "budgetLimited",
                            "complete",
                        ] {
                            goal_status(&mut output, "test-thread", Some("turn-1"), status)?;
                        }
                    }
                    let status = if scenario == "turn_failure" {
                        "failed"
                    } else {
                        "completed"
                    };
                    goal_turn(&mut output, "turn-1", status)?;
                    adaptive_turn = None;
                }
            }
            "turn/steer" if scenario.starts_with("blocked_") => {
                ensure!(params["expectedTurnId"].as_str() == adaptive_turn);
                let turn = adaptive_turn.context("missing turn")?;
                ensure!(params["input"].to_string().contains("rift status"));
                send(&mut output, json!({"id":id,"result":{"turnId":turn}}))?;
                if turn == "turn-2" {
                    if scenario == "blocked_again" {
                        // The final goal update can also arrive after turn completion.
                        goal_turn(&mut output, turn, "completed")?;
                        goal_status(&mut output, "test-thread", Some(turn), "blocked")?;
                    } else {
                        blocked_turn(&mut output, &environment, turn, 2)?;
                    }
                    adaptive_turn = None;
                    if scenario == "blocked_progress" {
                        run_report(
                            Path::new("rift"),
                            &environment,
                            &["report", "bound", "--value", "99"],
                            false,
                        )?;
                    }
                } else {
                    ensure!(scenario == "blocked_progress" && turn == "turn-3");
                    ensure!(params["input"].to_string().contains("bound_conflict"));
                    std::fs::write("after.sol", b"=obj= 4\nx 4\n")?;
                    run_report(
                        Path::new("rift"),
                        &environment,
                        &["report", "solution", "after.sol"],
                        true,
                    )?;
                }
            }
            "turn/steer" if scenario == "solver_plain" => {
                let feedback =
                    extract_fenced_json(params["input"][0]["text"].as_str().context("steer")?)?;
                send(&mut output, json!({"id":id,"result":{"turnId":"turn-1"}}))?;
                submit_plain(&environment, &feedback["snapshot"]["proof"])?;
            }
            "turn/steer" if scenario == "solver_real" => {
                let feedback =
                    extract_fenced_json(params["input"][0]["text"].as_str().context("steer")?)?;
                send(&mut output, json!({"id": id,"result":{"turnId":"turn-1"}}))?;
                submit_conditional(&environment, &feedback["snapshot"]["proof"])?;
            }
            "turn/steer" if matches!(scenario.as_str(), "binding_real" | "replay_real") => {
                let feedback =
                    extract_fenced_json(params["input"][0]["text"].as_str().context("steer")?)?;
                let proof = &feedback["snapshot"]["proof"];
                send(&mut output, json!({"id": id,"result":{"turnId":"turn-1"}}))?;
                let body = match feedback["kind"].as_str() {
                    Some("proof_goal") => {
                        let api = Path::new(environment["RIFT_API"].as_str().context("RIFT_API")?);
                        let src = api.join(format!("../lean/RIFTGoal/G{}.lean", proof["goal_id"]));
                        ensure!(std::fs::read_to_string(&src)?.contains("def RIFT.Goal"));
                        ensure!(src.metadata()?.permissions().readonly());
                        wait_for_state(&environment, Duration::from_secs(120), |s| {
                            s["proof"]["goal_id"] == proof["goal_id"]
                                && s["proof"]["status"] == "awaiting_proof"
                        })?;
                        ensure!(
                            src.with_extension("olean")
                                .metadata()?
                                .permissions()
                                .readonly()
                        );
                        prepare_proof(&environment, scenario == "binding_real")?;
                        "by sorry"
                    }
                    Some("proof_rejected") => {
                        let error = proof["last_error"].as_str().unwrap_or_default();
                        if proof["attempts"] == 1 {
                            ensure!(
                                error.contains("forbidden_axiom") && error.contains("sorryAx"),
                                "{proof}"
                            );
                        } else {
                            ensure!(
                                proof["attempts"] == 2 && error.contains("binding_mismatch"),
                                "{proof}"
                            );
                        }
                        if scenario == "replay_real" {
                            // Keep BaseModel.olean byte-identical. Change only a used
                            // declaration in another module, then restore it on retry.
                            let name = if proof["attempts"] == 1 { "OTHER" } else { "X" };
                            std::fs::write(
                                "Data/Parameters.lean",
                                format!("def xName := {name:?}\n"),
                            )?;
                            compile(&environment, "Data/Parameters")?;
                        }
                        "by
  have bits : ∀ x y : BitVec 8, x &&& (x ||| y) = x := by intro x y; bv_decide
  have n : 1 + 2 = (3 : Nat) := by decide +native
  intro x hx
  exact (fun (_ : 1 + 2 = (3 : Nat)) (_ : ∀ x y : BitVec 8, x &&& (x ||| y) = x) =>
    le_trans (by norm_num) (direct x hx)) n bits"
                    }
                    _ => bail!("unexpected Replay feedback {feedback}"),
                };
                let module = proof["module"].as_str().context("goal module")?;
                std::fs::write(
                    "Final.lean",
                    format!(
                        "import Proof\nimport {module}\nimport Std.Tactic.BVDecide\ntheorem solution : RIFT.Goal baseModel.denote := {body}\n"
                    ),
                )?;
                compile(&environment, "Final")?;
                run_report(
                    Path::new("rift"),
                    &environment,
                    &["proof", "finish", "./olean"],
                    true,
                )?;
                std::fs::write("olean/Final.olean", "changed after submission")?;
            }
            "turn/steer" if scenario == "inject" || scenario.starts_with("direct_") => {
                send(&mut output, json!({"id": id,"result":{"turnId":"turn-1"}}))?;
            }
            "turn/steer" => {
                ensure!(scenario == "steer", "unexpected steering request");
                if params["expectedTurnId"].as_str() != adaptive_turn {
                    send(
                        &mut output,
                        json!({"id":id,"error":{"code":-32600,"message":"turn ID mismatch"}}),
                    )?;
                    continue;
                }
                ensure!(
                    params["expectedTurnId"] == "turn-2",
                    "feedback must reach the continuation turn"
                );
                let prompt = params["input"][0]["text"]
                    .as_str()
                    .context("steering prompt")?;
                let feedback = extract_fenced_json(prompt)?;
                ensure!(
                    feedback["kind"] == "bound_conflict"
                        && feedback.get("time_limit_ms").is_none()
                        && feedback["snapshot"].get("time_limit_ms").is_none()
                        && feedback.get("remaining_ms").is_none()
                        && feedback["snapshot"].get("remaining_ms").is_none()
                        && feedback["snapshot"].get("resources").is_none(),
                    "steering feedback invalid or leaked budget: {feedback}"
                );
                send(
                    &mut output,
                    json!({"id":id,"result":{"turnId":params["expectedTurnId"]}}),
                )?;
                run_report(
                    report.as_deref().context("report path")?,
                    &environment,
                    &["report", "bound", "--value", "4"],
                    true,
                )?;
            }
            "turn/interrupt" => {
                if !observer {
                    ensure!(
                        params["turnId"].as_str() == adaptive_turn,
                        "wrong Adaptive turn interrupted"
                    );
                }
                send(&mut output, json!({"id":id,"result":{}}))?;
            }
            _ => bail!("unexpected mock Codex method {method}"),
        }
    }
    Ok(())
}

fn goal_status(
    output: &mut impl Write,
    thread: &str,
    turn: Option<&str>,
    status: &str,
) -> Result<()> {
    send(
        output,
        json!({"method":"thread/goal/updated","params":{
            "threadId":thread,"turnId":turn,"goal":{"threadId":thread,"status":status}
        }}),
    )
}

fn blocked_turn(output: &mut impl Write, env: &toml::Table, turn: &str, count: u64) -> Result<()> {
    for _ in 0..2 {
        goal_status(output, "test-thread", Some(turn), "blocked")?;
    }
    // Controller must already see the block while the turn is still alive.
    wait_for_status(env, |s| {
        let g = &s["adaptive"]["goal"];
        g["status"] == "blocked" && g["blocked_count"] == count && g["resume_count"] == count - 1
    })?;
    goal_turn(output, turn, "completed")
}

fn goal_turn(output: &mut impl Write, turn: &str, status: &str) -> Result<()> {
    let method = if status == "inProgress" {
        "turn/started"
    } else {
        "turn/completed"
    };
    send(
        output,
        json!({"method":method,"params":{
            "threadId":"test-thread","turn":{"id":turn,"status":status}
        }}),
    )
}

fn extract_fenced_json(markdown: &str) -> Result<Value> {
    let (_, body) = markdown
        .split_once("```json\n")
        .context("missing fenced json block")?;
    let (json_text, _) = body
        .split_once("\n```")
        .context("unterminated fenced json block")?;
    Ok(serde_json::from_str(json_text)?)
}

fn send(output: &mut impl Write, value: Value) -> Result<()> {
    serde_json::to_writer(&mut *output, &value)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}

fn command(report: &Path, env: &toml::Table) -> Command {
    let mut command = Command::new(report);
    command.env_clear();
    for (key, value) in env {
        if let Some(value) = value.as_str() {
            command.env(key, value);
        }
    }
    command
}

fn run_report(report: &Path, env: &toml::Table, args: &[&str], accepted: bool) -> Result<()> {
    let output = command(report, env).args(args).output()?;
    let reply: Value = serde_json::from_slice(&output.stdout)
        .with_context(|| String::from_utf8_lossy(&output.stderr).into_owned())?;
    ensure!(
        reply["accepted"].as_bool() == Some(accepted),
        "report response: {reply}"
    );
    Ok(())
}

fn wait_for_primal(report: &Path, env: &toml::Table) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        let status = command(report, env).args(["status", "--json"]).output()?;
        if status.status.success() {
            let state: Value = serde_json::from_slice(&status.stdout)?;
            if !state["effective"]["primal"].is_null() {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    bail!("baseline primal was not verified")
}

fn wait_for_status(env: &toml::Table, test: impl Fn(&Value) -> bool) -> Result<()> {
    wait_for_state(env, Duration::from_secs(4), test)
}

fn wait_for_state(
    env: &toml::Table,
    timeout: Duration,
    test: impl Fn(&Value) -> bool,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let output = command(Path::new("rift"), env)
            .args(["status", "--json"])
            .output()?;
        if output.status.success() && test(&serde_json::from_slice(&output.stdout)?) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("missing controller status")
}

fn compile(env: &toml::Table, name: &str) -> Result<()> {
    let path = env["LEAN_PATH"].as_str().context("LEAN_PATH")?;
    let out = command(Path::new("lean"), env)
        .env("LEAN_PATH", format!("olean:{path}"))
        .args([
            "-o",
            &format!("olean/{name}.olean"),
            &format!("{name}.lean"),
        ])
        .output()?;
    ensure!(
        out.status.success(),
        "Lean {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

const BIND: [&str; 6] = [
    "model",
    "bind",
    "--module",
    "BaseModel",
    "--decl",
    "baseModel",
];

fn model_source() -> String {
    let model = include_str!("../../../../lean/agent/BaseModel.lean").replace("\"X\"", "xName");
    format!("import Data.Parameters\n{model}")
}

fn start_replay(cli: &Path, env: &toml::Table) -> Result<()> {
    std::fs::write("candidate.sol", "=obj= 3\nX 3\n")?;
    run_report(cli, env, &["report", "solution", "candidate.sol"], true)?;
    run_report(cli, env, &["report", "bound", "--value", "3"], true)
}

// Acknowledge the goal notification before waiting for binding or the compiler.
fn prepare_proof(env: &toml::Table, bound: bool) -> Result<()> {
    let cli = Path::new("rift");
    std::fs::create_dir_all("olean/Data")?;
    if !bound {
        std::fs::create_dir("Data")?;
        std::fs::write("Data/Parameters.lean", "def xName := \"X\"\n")?;
    }
    std::fs::write("BaseModel.lean", model_source())?;
    std::fs::write(
        "Proof.lean",
        include_str!("../../../../lean/agent/Proof.lean"),
    )?;
    if !bound {
        let reply = command(cli, env)
            .args(["proof", "finish", "./olean"])
            .output()?;
        ensure!(
            !reply.status.success()
                && String::from_utf8_lossy(&reply.stderr).contains("binding_required"),
            "missing binding should prevent the submission"
        );
        run_report(cli, env, &BIND, true)?;
    }
    compile(env, "Data/Parameters")?;
    compile(env, "BaseModel")?;
    compile(env, "Proof")?;
    wait_for_state(env, Duration::from_secs(120), |s| {
        s["binding"]["status"] == "passed"
            && s["binding"]["base_model_hash"].is_string()
            && s["proof"]["attempts"] == 0
    })
}

fn compile_sub(env: &toml::Table, data: u32) -> Result<()> {
    std::fs::write(
        "Sub.lean",
        format!(
            r#"import BaseModel
open RIFT
def extra : Rat := {data}
def start : Fin 2 := ⟨0, by native_decide⟩
def sub (n : Nat) := build (.fin 2) (fun i => (if i = start then 1 else 2) + extra + n) colName
def capped (strict : Bool) := baseModel.addConstraint ⟨"IMP", .ge (Affine.var 0) (if strict then 4 else 3)⟩
def scalar (dir : Sense) : Model (Fin 1) where
  index := .fin 1
  column _ := ⟨"X", .real .negInf (.finite 2)⟩
  objective := ⟨dir, .var 0 + .const (1/2)⟩
"#
        ),
    )?;
    compile(env, "Sub")
}

fn submit_conditional(env: &toml::Table, proof: &Value) -> Result<()> {
    let module = proof["module"].as_str().context("goal module")?;
    let error = proof["last_error"].as_str().unwrap_or_default();
    let (argument, required) = match proof["attempts"].as_u64() {
        Some(0) => {
            wait_for_state(env, Duration::from_secs(120), |s| {
                s["proof"]["status"] == "awaiting_proof"
            })?;
            prepare_proof(env, false)?;
            std::fs::create_dir_all(".rift-solves/forged")?;
            std::fs::write(
                ".rift-solves/forged/receipt.json",
                r#"{"raw":{"bestBound":"4/1"}}"#,
            )?;
            (0, 4)
        }
        Some(1) => {
            ensure!(error.contains("no managed solves"), "{proof}");
            compile_sub(env, 0)?;
            std::fs::write(
                "Solve.lean",
                r#"import Sub
open RIFT
def main (args : List String) : IO Unit := do
  for a in args do
    let i := a.toNat!
    if let .error e ← HiGHS.solve (sub i) then throw (IO.userError (toString e))
  let strict := args == ["0"]
  for job in [HiGHS.solve baseModel, CPSAT.solve (capped strict), HiGHS.solve (scalar .max),
              HiGHS.solve (scalar .min)] do
    if let .error e ← job then throw (IO.userError (toString e))
"#,
            )?;
            let path = env["LEAN_PATH"].as_str().context("LEAN_PATH")?;
            let out = command(Path::new("lean"), env)
                .env("LEAN_PATH", format!("olean:{path}"))
                .args(["--run", "Solve.lean", "0"])
                .output()?;
            ensure!(
                out.status.success(),
                "solver failure {} {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            (0, 4)
        }
        Some(2) => {
            ensure!(
                error.contains("premise 2") && error.contains("3 < 4"),
                "{proof}"
            );
            (1, 3)
        }
        Some(3) => {
            ensure!(
                error.contains("premise 2")
                    && error.contains("model arguments differ")
                    && error.contains("sub 1")
                    && error.contains("sub 0"),
                "{proof}"
            );
            compile_sub(env, 1)?;
            (0, 3)
        }
        Some(4) => {
            ensure!(
                error.contains("premise 2")
                    && error.contains("definition or data dependencies changed"),
                "{proof}"
            );
            compile_sub(env, 0)?;
            (0, 3)
        }
        _ => bail!("unexpected feedback {proof}"),
    };
    let extras = if proof["attempts"] == 0 {
        "".to_owned()
    } else {
        format!(
            r#"
    (_ : IsLowerBound (sub {argument}).denote {required})
    (_ : IsLowerBound (scalar .max).denote (-(5/2)))
    (_ : IsUnboundedBelow (scalar .min).denote)
    (_ : IsInfeasible (capped true).denote)"#
        )
    };
    let sub = if proof["attempts"] == 0 {
        "BaseModel"
    } else {
        "Sub"
    };
    std::fs::write(
        "Final.lean",
        format!(
            r#"import {sub}
import {module}
import Mathlib.Tactic.NormNum
open RIFT
theorem solution (h : IsLowerBound baseModel.denote 3){extras} :
    IsLowerBound baseModel.denote 2.97 → RIFT.Goal baseModel.denote :=
  fun _ x hx => le_trans (by norm_num [RIFT.Goal]) (h x hx)
"#
        ),
    )?;
    compile(env, "Final")?;
    run_report(
        Path::new("rift"),
        env,
        &["proof", "finish", "./olean"],
        true,
    )
}

fn submit_plain(env: &toml::Table, proof: &Value) -> Result<()> {
    ensure!(proof["attempts"] == 0, "{proof}");
    let module = proof["module"].as_str().context("goal module")?;
    wait_for_state(env, Duration::from_secs(120), |s| {
        s["proof"]["status"] == "awaiting_proof" && s["binding"]["status"] == "translated"
    })?;
    std::fs::create_dir_all("olean")?;
    let model =
        Path::new(env["RIFT_SOURCE"].as_str().context("source")?).with_file_name("BaseModel.olean");
    std::fs::copy(model, "olean/BaseModel.olean")?;
    std::fs::write(
        "ToyAux.lean",
        r#"import RIFT
def aux : RIFT.Model (Fin 1) where
  index := .fin 1
  column _ := ⟨"x", .real .negInf .posInf⟩
  objective := ⟨.min, RIFT.Affine.const 0⟩
  groups := #[]
def discrete : RIFT.Model (Fin 1) :=
  { aux with column := fun _ => ⟨"z", .integer (.finite 0) (.finite 1)⟩ }
"#,
    )?;
    compile(env, "ToyAux")?;
    std::fs::write(
        "Solve.lean",
        r#"import ToyAux
def main : IO Unit := do
  for job in [RIFT.HiGHS.solve aux, RIFT.CPSAT.solve discrete] do
    if let .error e ← job then throw (IO.userError (toString e))
"#,
    )?;
    let path = env["LEAN_PATH"].as_str().context("LEAN_PATH")?;
    let out = command(Path::new("lean"), env)
        .env("LEAN_PATH", format!("olean:{path}"))
        .args(["--run", "Solve.lean"])
        .output()?;
    ensure!(
        out.status.success(),
        "solver failure {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::write(
        "Final.lean",
        format!(
            r#"import BaseModel
import {module}
import ToyAux
theorem solution (h : RIFT.IsLowerBound aux.denote 0)
    (_ : RIFT.IsLowerBound discrete.denote 0) : SparseGoal baseModel := by
  intro x _
  have hc : FixedBase.constant = 0 := by native_decide
  have ht : FixedBase.costs = #[] := by native_decide
  have ok : aux.denote.feasible (fun _ => 0) := by
    constructor
    · intro i
      exact ⟨True.intro,True.intro⟩
    · intro g hg
      change g ∈ (#[] : Array _) at hg
      simp at hg
  have t := h _ ok
  change (0 : ℝ) ≤ FixedBase.objective x
  change (0 : ℝ) ≤ ((0:Rat) : ℝ) + ([]:List ℝ).sum at t
  simpa [FixedBase.objective, FixedBase.direction, hc, ht] using t
"#
        ),
    )?;
    compile(env, "Final")?;
    run_report(
        Path::new("rift"),
        env,
        &["proof", "finish", "./olean"],
        true,
    )
}
