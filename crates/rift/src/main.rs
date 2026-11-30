mod agent;
mod artifact;
mod backend;
mod benchmark;
mod cli;
mod config;
mod framing;
mod ipc;
#[cfg(target_os = "linux")]
mod ipc_relay;
mod journal;
mod package;
mod report;
mod runtime;
mod session;
mod tui;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use cli::{BenchmarkCommand, Cli, Command, ConfigCommand, Format, SolveArgs};
use config::{Backend, Settings};
use rift_core::{
    mps,
    solution::Solution,
    state::TerminationReason,
    verifier::{Tolerances, verify},
};
use std::{
    fs::File,
    io::{self, BufReader, IsTerminal},
    path::Path,
    process::ExitCode,
};
use tokio_util::sync::CancellationToken;

#[tokio::main(worker_threads = 2)]
async fn main() -> ExitCode {
    match dispatch(Cli::parse()).await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("rift: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn dispatch(cli: Cli) -> Result<u8> {
    match cli.command {
        None => solve(cli.solve).await,
        Some(Command::Solve(args)) => solve(*args).await,
        Some(Command::Login {
            with_api_key,
            device_auth,
        }) => {
            agent::auth::Installation::locate()
                .await?
                .login(with_api_key, device_auth)
                .await?;
            Ok(0)
        }
        Some(Command::Logout) => {
            agent::auth::Installation::locate().await?.logout().await?;
            Ok(0)
        }
        Some(Command::Verify { model, solution }) => verify_solution(&model, &solution),
        Some(Command::Replay {
            session_directory,
            json,
            speed,
            from_event,
        }) => {
            let interactive = !json && io::stdin().is_terminal() && io::stdout().is_terminal();
            if interactive {
                tui::replay(&session_directory, speed.unwrap_or(1.0), from_event)?;
            } else {
                ensure!(
                    speed.is_none() && from_event.is_none(),
                    "playback controls require an interactive terminal"
                );
                let replayed = journal::replay(&session_directory, |_, _| {})?;
                println!("{}", serde_json::to_string_pretty(&replayed.result)?);
            }
            Ok(0)
        }
        Some(Command::Benchmark {
            command:
                BenchmarkCommand::Summarize {
                    session_directories,
                },
        }) => {
            benchmark::summarize(&session_directories)?;
            Ok(0)
        }
        Some(Command::Report { claim }) => Ok(if report::submit(claim).await? { 0 } else { 1 }),
        Some(Command::Status { json }) => {
            report::status(json).await?;
            Ok(0)
        }
        Some(Command::Backends) => {
            print_backends().await;
            Ok(0)
        }
        Some(Command::Doctor) => {
            println!("RIFT Environment Check\n");
            println!("Platform       {}", session::target());
            match agent::auth::Installation::locate().await {
                Ok(codex) => {
                    println!("Codex          {}", codex.version);
                    let auth = codex.authenticated().await.unwrap_or(false);
                    println!(
                        "Authentication {}",
                        if auth { "authenticated" } else { "required" }
                    );
                }
                Err(error) => println!("Codex          {error:#}"),
            }
            print_backends().await;
            for (name, commands) in [
                ("Python", &["python3"][..]),
                ("C++ compiler", &["c++", "clang++", "g++"][..]),
            ] {
                let available = commands
                    .iter()
                    .any(|command| backend::find_executable(command, std::iter::empty()).is_some());
                println!(
                    "{name:14} {}",
                    if available {
                        "available"
                    } else {
                        "unavailable"
                    }
                );
            }
            match runtime::probe_sandbox().await {
                Ok(probe) => {
                    println!("Filesystem     restricted sandbox available");
                    println!("Network        offline policy available");
                    match probe.executable_policy {
                        Ok(()) => {
                            println!("Executables    denied outside granted locations in probe")
                        }
                        Err(error) => println!("Executables    restricted PATH only ({error:#})"),
                    }
                }
                Err(error) => {
                    println!("Filesystem     sandbox probe failed ({error:#})");
                    println!("Network        unverified");
                }
            }
            let limits = runtime::resources::diagnose();
            println!("CPU limit      {limits}");
            println!("Memory limit   {limits}");
            Ok(0)
        }
        Some(Command::Config {
            command: ConfigCommand::Show,
        }) => {
            print!("{}", toml::to_string_pretty(&Settings::load()?)?);
            Ok(0)
        }
        Some(Command::Package {
            command: cli::PackageCommand::Install { name },
        }) => {
            package::install(&name).await?;
            Ok(0)
        }
        Some(Command::Package {
            command: cli::PackageCommand::Index { directory },
        }) => {
            print!("{}", package::index(&directory)?);
            Ok(0)
        }
        Some(Command::SandboxProbe { probe }) => {
            match probe {
                cli::SandboxProbe::Read { path } => {
                    use std::io::Read;
                    let mut file = File::open(path)?;
                    let mut byte = [0_u8; 1];
                    let _ = file.read(&mut byte)?;
                }
                cli::SandboxProbe::Write { path, create } => {
                    std::fs::OpenOptions::new()
                        .create(create)
                        .append(true)
                        .open(path)?;
                }
                cli::SandboxProbe::Tcp { address } => {
                    std::net::TcpStream::connect_timeout(
                        &address,
                        std::time::Duration::from_secs(1),
                    )?;
                }
                cli::SandboxProbe::EnvUnset { name } => {
                    ensure!(
                        std::env::var_os(name).is_none(),
                        "unexpected inherited variable"
                    );
                }
            }
            Ok(0)
        }
    }
}

async fn solve(args: SolveArgs) -> Result<u8> {
    let config = Settings::load()?.resolve(args)?;
    let metadata =
        std::fs::metadata(&config.mps).with_context(|| format!("open {}", config.mps.display()))?;
    ensure!(
        metadata.is_file(),
        "the MPS path must refer to a regular file"
    );
    let worker = backend::Worker::probe(config.settings.solver.backend).await?;
    let codex = agent::auth::Installation::locate().await?;
    codex.require_login(config.settings.ui.enabled).await?;
    if config.settings.solver.trust_agent {
        codex.announce_trust_policy()?;
    }
    let format = config.format;
    let requested_cancel = CancellationToken::new();
    let signal = tokio::spawn(cancel_on_signal(requested_cancel.clone()));
    let outcome = runtime::solve(config, worker, codex, requested_cancel).await;
    signal.abort();
    let outcome = outcome?;
    match format {
        Format::Json => println!("{}", serde_json::to_string_pretty(&outcome.result)?),
        Format::Jsonl => println!(
            "{}",
            serde_json::json!({
                "type": "session_finished",
                "elapsed_ms": outcome.result.termination.elapsed_ms,
                "status": outcome.result.status,
                "result": outcome.result,
            })
        ),
        Format::Text => println!(
            "{:?} | {:.3} s\n{}",
            outcome.result.status,
            outcome.result.elapsed_seconds,
            outcome.root.join("result.json").display()
        ),
    }
    Ok(match outcome.result.status {
        TerminationReason::Cancelled => 130,
        TerminationReason::Inconsistent | TerminationReason::Error => 2,
        _ => 0,
    })
}

async fn cancel_on_signal(cancel: CancellationToken) {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install termination signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = terminate.recv() => {},
    }
    cancel.cancel();
}

fn verify_solution(model: &Path, path: &Path) -> Result<u8> {
    let model = mps::parse_path(model)?;
    let file = File::open(path).with_context(|| format!("open solution {}", path.display()))?;
    let solution: Solution = serde_json::from_reader(BufReader::new(file))?;
    match verify(&model, solution, Tolerances::default()) {
        Ok(checked) => {
            println!(
                "{}",
                serde_json::json!({
                    "accepted": true,
                    "model_id": checked.model_id,
                    "quality": checked.quality,
                })
            );
            Ok(0)
        }
        Err(diagnostic) => {
            println!(
                "{}",
                serde_json::json!({ "accepted": false, "diagnostic": diagnostic })
            );
            Ok(1)
        }
    }
}

async fn print_backends() {
    let handles: Vec<_> = Backend::ALL
        .into_iter()
        .map(|backend| (backend, tokio::spawn(backend::Worker::probe(backend))))
        .collect();
    for (backend, handle) in handles {
        let description = match handle.await {
            Ok(Ok(worker)) => format!("{} ({})", worker.manifest.version, worker.path.display()),
            Ok(Err(error)) => format!("unavailable ({error:#})"),
            Err(error) => format!("probe failed ({error})"),
        };
        let label = backend.name();
        println!("{label:14} {description}");
    }
}
