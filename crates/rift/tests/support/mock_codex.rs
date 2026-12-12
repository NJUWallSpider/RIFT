use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const PROOF_CANDIDATE: &str = "-- verified
by
  intro x hx
  have bounds := hx.2 { lower := some 4, upper := none, entries := [(0, 1)] } (by simp [Rift.Target.model])
  have h : (4 : ℝ) ≤ x 0 := by
    simpa [Rift.InBounds, Rift.Activity] using bounds.1
  change ((Rift.Target.bound : ℚ) : ℝ) ≤ Rift.Target.model.CanonicalObjective x
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity] <;> linarith
";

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
    let proof = environment.contains_key("RIFT_PROOF_SESSION");
    let observer = !proof
        && !environment.contains_key("RIFT_REPORT_SOCKET")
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
            "command/exec" if proof => {
                let args = &params["command"];
                ensure!(
                    params["permissionProfile"] == "rift-proof"
                        && args[3] == "rift-proof-probe"
                        && !environment.contains_key("RIFT_REPORT_MAILBOX")
                        && !environment.contains_key("RIFT_REPORT_SOCKET"),
                    "proof commands need their own restricted sandbox"
                );
                let canary = Path::new(args[9].as_str().context("proof canary")?);
                ensure!(
                    canary.parent() == Some(cwd.as_path()),
                    "canary escaped proof workspace"
                );
                std::fs::write(canary, b"proof-sandbox\n")?;
                send(
                    &mut output,
                    json!({"id":id,"result":{"exitCode":0,"stdout":"","stderr":""}}),
                )?;
            }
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
            "command/exec" => {
                let args = &params["command"];
                let denied = scenario == "proof"
                    && args[1] == "sandbox-probe"
                    && args[3]
                        .as_str()
                        .is_some_and(|path| path.ends_with("/proof/.isolation"));
                send(
                    &mut output,
                    json!({"id":id,"result":{"exitCode":i32::from(denied),"stdout":"","stderr":""}}),
                )?;
            }
            "model/list" if observer => {
                send(
                    &mut output,
                    json!({"id":id,"result":{"data":[
                        {"model":"fixture-observer-mini","isDefault":true}
                    ]}}),
                )?;
            }
            "experimentalFeature/list" if observer || proof => {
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
                if proof {
                    ensure!(
                        params["permissions"] == "rift-proof"
                            && params["dynamicTools"] == json!([])
                            && params["ephemeral"] == true
                            && params["developerInstructions"]
                                .as_str()
                                .is_some_and(|text| text.contains("independent RIFT Proof Agent")),
                        "Proof needs its own instructions and restricted thread"
                    );
                } else if observer {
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
                let model = if proof {
                    "fixture-proof"
                } else if observer {
                    "fixture-observer-mini"
                } else {
                    "fixture-model"
                };
                send(
                    &mut output,
                    json!({"id":id,"result":{"thread":{"id":"test-thread"},"model":model}}),
                )?;
            }
            "turn/start" if proof => {
                ensure!(params["permissions"] == "rift-proof", "proof turn profile");
                turns += 1;
                let turn = format!("turn-{turns}");
                send(&mut output, json!({"id":id,"result":{"turn":{"id":turn}}}))?;
                let task = extract_fenced_json(
                    params["input"][0]["text"]
                        .as_str()
                        .context("proof prompt")?,
                )?;
                let evidence = std::fs::read_to_string(
                    task["archived_evidence_path"]
                        .as_str()
                        .context("archived proof evidence")?,
                )?;
                ensure!(
                    evidence == "x >= 4 permits the weaker dual bound 3\n",
                    "wrong archived proof evidence"
                );
                let target = Path::new(
                    task["target_path"]
                        .as_str()
                        .context("protected proof target")?,
                );
                ensure!(target.is_file(), "proof turn missing its generated target");
                let transcript = Path::new(
                    task["adaptive_transcript"]
                        .as_str()
                        .context("Adaptive transcript")?,
                );
                ensure!(
                    std::fs::read_to_string(transcript)?.contains("turn/started"),
                    "proof turn missing Adaptive history"
                );
                let workspace = Path::new(
                    task["adaptive_workspace"]
                        .as_str()
                        .context("Adaptive workspace")?,
                );
                ensure!(
                    std::fs::read_to_string(workspace.join("bound.txt"))? == evidence,
                    "proof turn missing Adaptive workspace evidence"
                );
                let directory = cwd.join(task["task_id"].as_str().context("proof task ID")?);
                std::fs::write(directory.join("Candidate.lean"), PROOF_CANDIDATE)?;
                send(
                    &mut output,
                    json!({"method":"item/completed","params":{
                        "threadId":"test-thread","item":{"type":"agentMessage","text":"Read Adaptive evidence and wrote candidate."}
                    }}),
                )?;
                goal_turn(&mut output, &turn, "completed")?;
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
                if scenario != "observer_silent" {
                    send(
                        &mut output,
                        json!({"method":"item/completed","params":{
                            "threadId":"test-thread","item":{"type":"agentMessage","text":"Observed solver progress."}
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
                if matches!(
                    scenario.as_str(),
                    "cooperate" | "steer" | "unbounded" | "proof"
                ) {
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
                    let source = &context["highs_source"];
                    ensure!(
                        !context_md.contains("c_cpp_source:")
                            && (source.is_null() || source["path"] == "highs-source")
                            && context_md.matches("highs-source").count() <= 1
                            && context["status"]["command"] == json!(["rift", "status", "--json"])
                            && context["report"]["command_prefix"] == json!(["rift", "report"]),
                        "expected one HiGHS source path and PATH-based Controller commands"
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
                    } else if scenario == "proof" {
                        std::fs::write("bound.txt", b"x >= 4 permits the weaker dual bound 3\n")?;
                        let pending = command(&path, &environment)
                            .args(["report", "bound", "--value", "3", "--evidence", "bound.txt"])
                            .output()?;
                        let reply: Value =
                            serde_json::from_slice(&pending.stdout).with_context(|| {
                                String::from_utf8_lossy(&pending.stderr).into_owned()
                            })?;
                        ensure!(
                            pending.status.success()
                                && reply["accepted"] == false
                                && reply["proof_status"] == "pending"
                                && reply["claim_id"].is_u64(),
                            "strict bound report did not return a pending receipt: {reply}"
                        );
                        std::fs::write(cwd.join("proof-receipt.json"), pending.stdout)?;
                        goal_turn(&mut output, turn, "completed")?;
                        return Ok(());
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
