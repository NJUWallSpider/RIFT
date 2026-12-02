mod agent;
mod artifact;
mod backend;
mod benchmark;
mod bootstrap;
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
    ModelId, dependencies,
    miplib::{self, SolutionChecker},
    state::TerminationReason,
};
use std::{
    fs::File,
    io::{self, IsTerminal},
    path::Path,
    process::ExitCode,
};
use tokio_util::sync::CancellationToken;

#[tokio::main(worker_threads = 2)]
async fn main() -> ExitCode {
    let result = if std::env::args_os().len() == 1 {
        bootstrap::setup(Vec::new(), false).await.map(|()| 0)
    } else {
        dispatch(Cli::parse()).await
    };
    match result {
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
        Some(Command::Setup { optional, yes }) => {
            bootstrap::setup(optional, yes).await?;
            Ok(0)
        }
        Some(Command::Login {
            with_api_key,
            device_auth,
            yes,
        }) => {
            bootstrap::codex(yes)
                .await?
                .login(with_api_key, device_auth)
                .await?;
            Ok(0)
        }
        Some(Command::Logout) => {
            agent::auth::Installation::locate().await?.logout().await?;
            Ok(0)
        }
        Some(Command::Verify {
            model,
            solution,
            yes,
        }) => {
            bootstrap::checker(yes).await?;
            verify_solution(&model, &solution)
        }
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
            println!("Dependencies   {}", dependencies::root()?.display());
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
            match miplib::version() {
                Ok(version) => println!("Checker        {version}"),
                Err(error) => println!("Checker        {error}"),
            }
            print_backends().await;
            for (label, name) in [("GMP", "gmp"), ("Python", "python")] {
                let installed = dependencies::installed(name).is_some();
                println!(
                    "{label:14} {}{}",
                    dependencies::version(name),
                    if installed { "" } else { " is not installed" }
                );
            }
            match bootstrap::local_uv().await {
                Ok(uv) => println!(
                    "uv             {} ({})",
                    dependencies::version("uv"),
                    uv.display()
                ),
                Err(error) => println!("uv             {error:#}"),
            }
            let compiler = ["c++", "clang++", "g++"]
                .into_iter()
                .any(|command| backend::find_executable(command, std::iter::empty()).is_some());
            println!(
                "C++ compiler   {}",
                if compiler { "available" } else { "unavailable" }
            );
            for (label, description) in runtime::resources::diagnose() {
                println!("{label:14} {description}");
            }
            Ok(0)
        }
        Some(Command::Config {
            command: ConfigCommand::Show,
        }) => {
            print!("{}", toml::to_string_pretty(&Settings::load()?)?);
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
                #[cfg(target_os = "macos")]
                cli::SandboxProbe::Unix { path } => {
                    std::os::unix::net::UnixStream::connect(path)?;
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
    let yes = args.yes;
    let mut config = Settings::load()?.resolve(args)?;
    let metadata =
        std::fs::metadata(&config.mps).with_context(|| format!("open {}", config.mps.display()))?;
    ensure!(
        metadata.is_file(),
        "the MPS path must refer to a regular file"
    );
    let uv = bootstrap::prepare_solve(&mut config, yes).await?;
    let backend = config.settings.solver.backend;
    let worker =
        backend::Worker::probe_selected(backend, config.local_solvers.get(backend.name())).await?;
    let codex = agent::auth::Installation::locate().await?;
    codex.require_login(config.settings.ui.enabled).await?;
    let format = config.format;
    let requested_cancel = CancellationToken::new();
    let signal = tokio::spawn(cancel_on_signal(requested_cancel.clone()));
    let outcome = runtime::solve(config, worker, codex, uv, requested_cancel).await;
    signal.abort();
    let outcome = outcome?;
    match format {
        Format::Json => println!("{}", serde_json::to_string_pretty(&outcome.result)?),
        Format::Jsonl => {}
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
    let metadata = model
        .metadata()
        .with_context(|| format!("open {}", model.display()))?;
    ensure!(metadata.is_file(), "MPS input must be a regular file");
    let file = File::open(model).with_context(|| format!("open {}", model.display()))?;
    let model_id = ModelId(blake3::Hasher::new().update_reader(file)?.finalize());
    let checker = SolutionChecker::new(model)?;
    match checker.check(path, || false) {
        Ok(checked) => {
            println!(
                "{}",
                serde_json::json!({
                    "accepted": true,
                    "model_id": model_id,
                    "trust": "miplib_verified",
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
