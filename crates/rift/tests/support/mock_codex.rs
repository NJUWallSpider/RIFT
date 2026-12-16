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
    let mut adaptive_instructions = None;
    let mut adaptive_turn = None;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let Some(method) = request["method"].as_str() else {
            continue;
        };
        if let Some(trace) = &mut trace {
            writeln!(trace, "{method}")?;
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
                let research;
                let text = if path.ends_with("/proof-agent/research.jsonl") {
                    research = std::fs::read_to_string(path)?;
                    &research
                } else if path.ends_with("/baseline.log") {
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
                    ensure!(
                        params["ephemeral"] == false,
                        "Codex goals require persistent threads"
                    );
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
                        && readable["events"].is_string()
                        && readable["status"].is_string(),
                    "observer update missing readable_paths: {update_json}"
                );
                let excerpts = &update_json["log_excerpts"];
                ensure!(
                    excerpts["baseline_log"]["text"] == "Baseline log fixture"
                        && excerpts["adaptive_transcript"]["text"] == "Adaptive log fixture",
                    "observer update missing log excerpts: {update_json}"
                );
                let mut message = "Observed solver progress.";
                if scenario == "formal" {
                    ensure!(
                        readable["proof_workspace"].is_string()
                            && readable["proof_transcript"].is_string()
                            && readable["draft_receipts"].is_string(),
                        "missing Proof paths"
                    );
                    if update_json["trigger"] == "proof_progress"
                        && excerpts["proof_transcript"]["text"]
                            .as_str()
                            .is_some_and(|log| log.contains("Solution.lean"))
                        && update_json["snapshot"]["adaptive_cutoff"].is_number()
                        && update_json["proof_progress"]
                            .as_array()
                            .is_some_and(|rows| {
                                rows.iter().any(|row| {
                                    row["type"] == "draft"
                                        && (row["status"] == "preparing"
                                            || (row["status"] == "accepted"
                                                && row["theorem_hit"] == false
                                                && row["fact_hits"] == 0))
                                })
                            })
                    {
                        message = "Proof draft activity after Adaptive finished.";
                    }
                }
                if scenario != "observer_silent" {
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
                            .is_some_and(|goal| goal.contains("Controller"))
                        && params.get("tokenBudget").is_none(),
                    "unexpected goal request: {params}"
                );
                if scenario == "disconnect" {
                    return Ok(());
                }
                goal_turn(&mut output, "turn-1", "inProgress")?;
                adaptive_turn = Some("turn-1");
                if matches!(scenario.as_str(), "formal" | "independent") {
                    let proof = environment.contains_key("RIFT_VERIFT_SKILL");
                    let prompt = adaptive_instructions.as_deref().context("role prompt")?;
                    if proof {
                        let brief = include_str!("../../../../prompts/proof.md");
                        let goal = include_str!("../../../../prompts/proof-goal.md");
                        ensure!(
                            prompt.contains("已安装的 VERIFT Skill 参考资料")
                                && prompt.contains("## 当前会话")
                                && prompt.contains(brief.trim())
                                && prompt.contains("## 准备、预取与核验")
                                && params["objective"] == goal.trim(),
                            "missing proof brief"
                        );
                        send(
                            &mut output,
                            json!({"method":"item/started","params":{
                                "threadId":"test-thread","item":{"type":"commandExecution","command":"lean Solution.lean"}
                            }}),
                        )?;
                        if scenario == "independent" {
                            let dir = std::env::var("RIFT_TEST_SUBMISSION")?;
                            let output = command(Path::new("rift-proof"), &environment)
                                .args([
                                    "submit",
                                    "--case",
                                    &format!("{dir}/case"),
                                    "--proof",
                                    &format!("{dir}/proof"),
                                ])
                                .output()?;
                            let ack: Value = serde_json::from_slice(&output.stdout)?;
                            ensure!(
                                output.status.success()
                                    && ack["requested"] == "1471"
                                    && ack["goal"].as_u64().is_some_and(|n| n > 0),
                                "direct submit: {ack}"
                            );
                        } else {
                            submit_formal(&environment)?;
                        }
                    } else {
                        ensure!(
                            !prompt.contains("VERIFT") && !prompt.contains("Proof Agent"),
                            "private disclosure"
                        );
                        if scenario == "independent" {
                            let dir = std::env::var("RIFT_TEST_SUBMISSION")?;
                            run_report(
                                Path::new("rift"),
                                &environment,
                                &["report", "solution", &format!("{dir}/best.sol")],
                                true,
                            )?;
                            run_report(Path::new("rift"), &environment, &["finish"], true)?;
                        } else {
                            submit_candidate(&environment)?;
                        }
                    }
                    goal_turn(&mut output, "turn-1", "completed")?;
                    adaptive_turn = None;
                    send(
                        &mut output,
                        json!({"method":"thread/goal/updated","params":{"threadId":"test-thread","goal":{"status":"complete"}}}),
                    )?;
                } else if matches!(scenario.as_str(), "cooperate" | "steer" | "unbounded") {
                    let prompt = adaptive_instructions.as_deref().context("initial prompt")?;
                    if scenario == "cooperate" {
                        goal_turn(&mut output, "turn-1", "completed")?;
                        goal_turn(&mut output, "turn-2", "inProgress")?;
                        adaptive_turn = Some("turn-2");
                    }
                    let turn = adaptive_turn.unwrap();
                    let context_path = extract_context_path(prompt)?;
                    let context_md = std::fs::read_to_string(&context_path)
                        .with_context(|| format!("read {context_path}"))?;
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
                        cwd.join("../../input/context.md").canonicalize()?
                            == Path::new(&context_path)
                            && context["workspace"] == "."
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
                        !context_md.contains("c_cpp_source:")
                            && context["status"]["command"] == json!(["rift", "status", "--json"])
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
                    if scenario == "steer" {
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
            "turn/steer" => {
                if matches!(scenario.as_str(), "formal" | "independent") {
                    send(
                        &mut output,
                        json!({"id":id,"result":{"turnId":params["expectedTurnId"]}}),
                    )?;
                    continue;
                }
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

fn extract_context_path(prompt: &str) -> Result<String> {
    let marker = "run context RIFT provides: `";
    let rest = prompt
        .split_once(marker)
        .context("initial prompt missing context_path")?
        .1;
    let path = rest
        .split_once('`')
        .context("initial prompt context_path missing closing backtick")?
        .0;
    Ok(path.to_owned())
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

fn submit_candidate(env: &toml::Table) -> Result<()> {
    let rift = Path::new("rift");
    std::fs::write("candidate.sol", b"=obj= 4\nX 2\nY 1\n")?;
    std::fs::write("method.md", b"Demand and X <= 2 imply X + 2Y >= 4.\n")?;
    run_report(rift, env, &["report", "method", "method.md"], true)?;
    let submit = || {
        command(rift, env)
            .env("RIFT_REQUEST_ID", "46110721-af81-49a9-8292-34c8abffe25e")
            .args(["report", "bound", "--value", "4", "--evidence", "method.md"])
            .output()
    };
    let original = submit()?;
    let retry = submit()?;
    ensure!(
        original.status.success() && retry.stdout == original.stdout,
        "report retry changed ACK"
    );
    run_report(rift, env, &["report", "solution", "candidate.sol"], true)?;
    run_report(rift, env, &["finish"], true)
}

fn submit_formal(env: &toml::Table) -> Result<()> {
    let invoke = |args: &[&str]| -> Result<Value> {
        let out = command(Path::new("rift-proof"), env).args(args).output()?;
        ensure!(
            out.status.success(),
            "proof command: {} {}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let events = invoke(&["events", "--after", "0"])?;
        if events["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "adaptive_finished")
        {
            let text = events.to_string();
            ensure!(
                text.contains("证明目标 G1")
                    && text.contains("全局下界")
                    && text.contains("已完成工作"),
                "incomplete event projection: {text}"
            );
            break;
        }
        ensure!(Instant::now() < deadline, "no finish");
        std::thread::sleep(Duration::from_millis(100));
    }
    let status = invoke(&["status", "--json"])?;
    ensure!(status["goal"]["id"] == 1, "missing proof goal {status}");
    let path = std::env::var("RIFT_TEST_SUBMISSION")?;
    let submit = || -> Result<()> {
        let reply = invoke(&[
            "submit",
            "--goal",
            "G1",
            "--case",
            &format!("{path}/case"),
            "--proof",
            &format!("{path}/proof"),
        ])?;
        ensure!(
            reply["attempt_id"].is_string(),
            "missing verification attempt"
        );
        Ok(())
    };
    let mut verify = command(Path::new("verift"), env)
        .args([
            "--json",
            "verify",
            "--case",
            &format!("{path}/case/case.json"),
            "--proof-dir",
            &format!("{path}/proof"),
            "--out",
            "verified.json",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let concurrent = std::env::var("RIFT_TEST_CONCURRENT_SUBMIT").as_deref() == Ok("1");
    if concurrent {
        let limit = Instant::now() + Duration::from_secs(30);
        loop {
            let status = invoke(&["status", "--json"])?;
            if let Some(id) = status["attempts"][0].as_str() {
                let draft = invoke(&["result", "--attempt", id])?;
                ensure!(
                    draft["operation"] == "verify" && draft["status"] == "preparing",
                    "draft already finished: {draft}"
                );
                submit()?;
                break;
            }
            ensure!(
                Instant::now() < limit && verify.try_wait()?.is_none(),
                "no active draft"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let verify = verify.wait_with_output()?;
    ensure!(
        verify.status.success(),
        "delegation failed: {} {}",
        String::from_utf8_lossy(&verify.stdout),
        String::from_utf8_lossy(&verify.stderr)
    );
    let result: Value = serde_json::from_slice(&verify.stdout)?;
    ensure!(
        result["rift_draft"].is_string() && result["cache_hit"] == false,
        "not a cold managed draft"
    );
    if !concurrent {
        ensure!(
            invoke(&["status", "--json"])?["goal"]["id"] == 1,
            "draft wrongly closed goal"
        );
        submit()?;
    }
    Ok(())
}
