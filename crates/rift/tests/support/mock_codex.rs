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
        println!("codex-cli 0.172.0");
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
    let proof = cwd.ends_with("proof/workspace");
    let finish = if proof { "proof" } else { "solve" };
    let mut adaptive_instructions = None;
    let mut adaptive_turn = None;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let Some(method) = request["method"].as_str() else {
            continue;
        };
        if let Some(trace) = &mut trace {
            let agent = if proof { "proof " } else { "" };
            trace.write_all(format!("{agent}{method}\n").as_bytes())?;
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
                } else if path.ends_with("/proof/transcript.jsonl") {
                    "Verifier log fixture"
                } else {
                    anyhow::bail!("unexpected observer log path {path}");
                };
                send(
                    &mut output,
                    json!({"id":id,"result":{"exitCode":0,"stdout":text,"stderr":""}}),
                )?;
            }
            "command/exec"
                if proof
                    && scenario == "verifier_progress"
                    && params["command"][2]
                        .as_str()
                        .is_some_and(|p| p.ends_with("/check_expand.py")) =>
            {
                let result = match params["command"][3].as_str() {
                    Some("1") => {
                        std::fs::write("expand.ready", "2")?;
                        json!({"exitCode":1, "stdout":"FAIL. wrong coefficient", "stderr":""})
                    }
                    Some("2") => json!({"exitCode":0, "stdout":"PASS. data matched", "stderr":""}),
                    _ => anyhow::bail!("unexpected expansion check"),
                };
                send(&mut output, json!({"id":id,"result":result}))?;
            }
            "command/exec" => send(
                &mut output,
                json!({"id":id,"result":{"exitCode":0,"stdout":"","stderr":""}}),
            )?,
            "model/list" if observer => {
                send(
                    &mut output,
                    json!({"id":id,"result":{"data":[
                        {"model":"fixture-observer-mini","isDefault":true}
                    ]}}),
                )?;
            }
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
                        && readable["proof_workspace"]
                            .as_str()
                            .is_some_and(|p| p.ends_with("/proof/workspace"))
                        && readable["proof_transcript"]
                            .as_str()
                            .is_some_and(|p| p.ends_with("/proof/transcript.jsonl"))
                        && readable["events"].is_string()
                        && readable["status"].is_string(),
                    "observer update missing readable_paths: {update_json}"
                );
                let excerpts = &update_json["log_excerpts"];
                ensure!(
                    excerpts["baseline_log"]["text"] == "Baseline log fixture"
                        && excerpts["adaptive_transcript"]["text"] == "Adaptive log fixture"
                        && excerpts["proof_transcript"]["text"] == "Verifier log fixture"
                        && (prompt.contains("Verifier (Agent 2)")
                            || prompt.contains("验证者（Agent 2）")),
                    "observer update missing log excerpts: {update_json}"
                );
                if scenario != "observer_silent" {
                    let message = if scenario == "verifier_progress"
                        && update_json["snapshot"]["expansion"]["status"] == "passed"
                    {
                        ensure!(
                            update_json["snapshot"]["finishes"]["proof_ms"].is_null(),
                            "expansion finished the proof"
                        );
                        "Verifier matched the MPS on attempt 2."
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
                    continue;
                }
                ensure!(
                    status == "active"
                        && params["origin"] == "user"
                        && params["objective"]
                            .as_str()
                            .is_some_and(|goal| goal.contains(&format!("rift {finish} finish")))
                        && params.get("tokenBudget").is_none(),
                    "unexpected goal request: {params}"
                );
                let prompt = adaptive_instructions.as_deref().context("agent prompt")?;
                ensure!(
                    prompt.contains(&format!("rift {finish} finish"))
                        && !prompt.contains("rift finish"),
                    "wrong completion command"
                );
                ensure!(
                    prompt.contains("peer/PROGRESS.md") == proof,
                    "wrong agent role"
                );
                let (template, context) = if proof {
                    ("proof.md", "proof-context.md")
                } else {
                    ("adaptive.md", "context.md")
                };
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
                if proof && scenario == "verifier_progress" {
                    std::fs::write("expand.ready", "1")?;
                }
                if scenario == "disconnect" {
                    return Ok(());
                }
                goal_turn(&mut output, "turn-1", "inProgress")?;
                adaptive_turn = Some("turn-1");
                let cli = Path::new("rift");
                if matches!(
                    scenario.as_str(),
                    "solve_first" | "proof_first" | "solve_only" | "proof_only"
                ) {
                    let first = scenario.starts_with(finish);
                    if first {
                        run_report(cli, &environment, &[finish, "finish"], true)?;
                        if scenario.ends_with("first") {
                            // This app-server exits normally before the other agent reports.
                            return Ok(());
                        }
                        if scenario.ends_with("only") {
                            run_report(cli, &environment, &[finish, "finish"], true)?;
                            let wrong = if proof { "solve" } else { "proof" };
                            let other = command(cli, &environment)
                                .args([wrong, "finish"])
                                .output()?;
                            ensure!(
                                !other.status.success(),
                                "other role finished from this workspace"
                            );
                            std::fs::write(cwd.join("wrong-role.txt"), other.stderr)?;
                        }
                    } else if scenario.ends_with("first") {
                        wait_for_status(&environment, |status| {
                            status["finishes"][if proof { "solve_ms" } else { "proof_ms" }]
                                .is_number()
                        })?;
                        std::thread::sleep(Duration::from_millis(300));
                        run_report(cli, &environment, &[finish, "finish"], true)?;
                    }
                } else if scenario == "inject" {
                    if !proof {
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
                                wait_for_status(&environment, |s| {
                                    !s["baseline"]["dual"].is_null()
                                })?;
                            }
                        }
                        wait_for_status(&environment, |s| s["baseline"]["status"] == "completed")?;
                    }
                    run_report(cli, &environment, &[finish, "finish"], true)?;
                } else if scenario == "joint"
                    || (proof && matches!(scenario.as_str(), "cooperate" | "steer" | "unbounded"))
                {
                    if !proof {
                        wait_for_status(&environment, |status| !status["provisional"].is_null())?;
                    }
                    run_report(cli, &environment, &[finish, "finish"], true)?;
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
                    for forbidden in [
                        "schema_version",
                        "cpu_threads",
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
                        python["python"] == "../../tools/.venv/bin/python"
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
                        std::fs::write("evidence.txt", b"x = 4 + t, t >= 0; objective = -4 - t\n")?;
                        run_report(
                            &path,
                            &environment,
                            &["report", "unbounded", "--evidence", "evidence.txt"],
                            true,
                        )?;
                    } else {
                        wait_for_primal(&path, &environment)?;
                        std::fs::write("bound.txt", b"test bound evidence\n")?;
                        run_report(
                            &path,
                            &environment,
                            &[
                                "report",
                                "bound",
                                "--value",
                                "99",
                                "--evidence",
                                "bound.txt",
                            ],
                            false,
                        )?;
                    }
                    if scenario != "steer" {
                        run_report(cli, &environment, &["solve", "finish"], true)?;
                    } else {
                        goal_turn(&mut output, "turn-1", "completed")?;
                        goal_turn(&mut output, "turn-2", "inProgress")?;
                        adaptive_turn = Some("turn-2");
                    }
                } else if scenario != "await_stop" {
                    let status = if scenario == "turn_failure" {
                        "failed"
                    } else {
                        "completed"
                    };
                    goal_turn(&mut output, "turn-1", status)?;
                    adaptive_turn = None;
                }
            }
            "turn/steer" if scenario == "inject" => {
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
                    &["report", "bound", "--value", "4", "--evidence", "bound.txt"],
                    true,
                )?;
                run_report(Path::new("rift"), &environment, &["solve", "finish"], true)?;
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
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        let output = command(Path::new("rift"), env)
            .args(["status", "--json"])
            .output()?;
        if output.status.success() && test(&serde_json::from_slice(&output.stdout)?) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    bail!("missing controller status")
}
