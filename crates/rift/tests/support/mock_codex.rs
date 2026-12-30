use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[path = "mock_codex/goals.rs"]
mod goals;
#[path = "mock_codex/lean.rs"]
mod lean;
#[path = "mock_codex/observer.rs"]
mod observer;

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
                observer::turn(&mut output, &scenario, params, id, turns)?;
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
                    goals::direct(&mut output, report, params, prompt, &cwd, &environment)?;
                    adaptive_turn = Some("turn-1");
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
                let context = goals::context(params, prompt, &cwd, &environment)?;
                if scenario == "disconnect" {
                    return Ok(());
                }
                (adaptive_turn, report) =
                    goals::begin(&mut output, &scenario, &cwd, context, &environment)?;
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
            "turn/steer"
                if matches!(
                    scenario.as_str(),
                    "binding_real" | "replay_real" | "solver_real"
                ) =>
            {
                lean::steer(&mut output, &scenario, id, params, &environment)?;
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
