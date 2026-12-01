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
    if args.iter().any(|arg| arg == "login" || arg == "logout") {
        if scenario == "unauthenticated" {
            std::process::exit(1);
        }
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
    let trace = std::env::var_os("RIFT_TEST_CODEX_TRACE")
        .map(|path| OpenOptions::new().append(true).create(true).open(path))
        .transpose()?;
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
            "command/exec" => {
                if let Some(args) = params["command"].as_array()
                    && args.last().and_then(Value::as_str) == Some("--create")
                    && let Some(path) = args.get(3).and_then(Value::as_str)
                {
                    std::fs::write(path, b"")?;
                }
                let denied = params["command"].as_array().is_some_and(|args| {
                    let last = args.last().and_then(Value::as_str).unwrap_or_default();
                    let operation = args.get(2).and_then(Value::as_str);
                    last.contains(".rift-probe-private")
                        || last.contains(".rift-probe-link")
                        || matches!(operation, Some("tcp" | "unix"))
                        || (last.ends_with("model.mps") && operation == Some("write"))
                });
                send(
                    &mut output,
                    json!({"id":id,"result":{
                        "exitCode": if denied { 1 } else {0}, "stdout":"","stderr":"",
                    }}),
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
            "experimentalFeature/list" if observer => {
                let mut data: Vec<_> = [
                    "shell_tool",
                    "apps",
                    "plugins",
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
                .collect();
                data.push(json!({"name":"unified_exec","enabled":true}));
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
                        params["environments"] == json!([]),
                        "observer thread has environment access"
                    );
                    ensure!(
                        params["dynamicTools"] == json!([]),
                        "observer thread has dynamic tools"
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
                turns += 1;
                let turn = format!("turn-{turns}");
                send(&mut output, json!({"id":id,"result":{"turn":{"id":turn}}}))?;
                if observer {
                    ensure!(
                        params["permissions"] == "rift-observer",
                        "observer must have a separate profile"
                    );
                    ensure!(
                        params["environments"] == json!([]),
                        "observer turn has environment access"
                    );
                    send(
                        &mut output,
                        json!({"method":"item/completed","params":{
                            "threadId":"test-thread","item":{"type":"agentMessage","text":"Observed solver progress."}
                        }}),
                    )?;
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
                } else if turns == 1 && matches!(scenario.as_str(), "cooperate" | "steer") {
                    let prompt = params["input"][0]["text"]
                        .as_str()
                        .context("initial prompt")?;
                    let context = prompt.rsplit_once("\n{").context("initial context")?.1;
                    let context: Value = serde_json::from_str(&format!("{{{context}"))?;
                    let python = &context["python_environment"];
                    ensure!(
                        python["python"]
                            .as_str()
                            .is_some_and(|path| path.ends_with("/.venv/bin/python"))
                            && python["uv"]
                                .as_str()
                                .is_some_and(|path| path.ends_with("/tools/bin/uv"))
                            && python["packages"].is_object()
                            && context.get("wheelhouse_path").is_none(),
                        "expected the prepared Python environment in the initial prompt"
                    );
                    let path = PathBuf::from(
                        context["report_command"]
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
                        let solution_path = cwd.join("agent-solution.json");
                        std::fs::write(
                            &solution_path,
                            br#"{"schema_version":1,"format":"dense","values":[4]}"#,
                        )?;
                        run_report(
                            &path,
                            &environment,
                            &["report", "solution", "agent-solution.json"],
                            true,
                        )?;
                    } else {
                        wait_for_primal(&path, &environment)?;
                        run_report(
                            &path,
                            &environment,
                            &["report", "bound", "--value", "99"],
                            false,
                        )?;
                    }
                } else if scenario == "disconnect" {
                    return Ok(());
                } else {
                    let error = (scenario == "turn_failure")
                        .then(|| json!({"codexErrorInfo":"serverOverloaded","retryAfterMs":1}));
                    let status = if error.is_some() {
                        "failed"
                    } else {
                        "completed"
                    };
                    send(
                        &mut output,
                        json!({"method":"turn/completed","params":{
                            "threadId":"test-thread","turn":{"id":turn,"status":status,"error":error}
                        }}),
                    )?;
                }
            }
            "turn/steer" => {
                ensure!(scenario == "steer", "unexpected steering request");
                let prompt = params["input"][0]["text"]
                    .as_str()
                    .context("steering prompt")?;
                ensure!(
                    prompt.contains("bound_conflict"),
                    "steering omitted the conflict"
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
            "turn/interrupt" => send(&mut output, json!({"id":id,"result":{}}))?,
            _ => bail!("unexpected mock Codex method {method}"),
        }
    }
    Ok(())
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
