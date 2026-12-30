mod agent;
mod artifact;
mod backend;
mod bootstrap;
mod cli;
mod compare;
mod config;
mod framing;
mod install;
mod ipc;
#[cfg(target_os = "linux")]
mod ipc_relay;
mod journal;
mod package;
mod proof;
mod report;
mod runs;
mod runtime;
mod session;
mod tui;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use cli::{Cli, Command, ConfigCommand, Format, SolveArgs};
use config::{Backend, Settings};
use rift_core::{
    ModelId, dependencies,
    miplib::{self, SolutionChecker},
    state::TerminationReason,
};
use std::{fs::File, path::Path, process::ExitCode};
use tokio_util::sync::CancellationToken;

#[tokio::main(worker_threads = 2)]
async fn main() -> ExitCode {
    let result = if std::env::args_os().len() == 1 {
        // Starting RIFT should work before installing the solve toolchain.
        tui::welcome();
        Ok(0)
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
        Some(Command::Demo {
            no_tui,
            language,
            theme,
        }) => {
            tui::demo::run(no_tui, language.as_deref(), theme)?;
            Ok(0)
        }
        Some(Command::Start {
            mps,
            keep_input,
            yes,
            device_auth,
            no_tui,
            language,
            time_limit,
        }) => {
            let args = SolveArgs {
                mps,
                keep_input,
                yes,
                no_tui,
                language,
                time_limit,
                ..Default::default()
            };
            start(args, device_auth).await
        }
        Some(Command::Solve { args }) => solve(*args).await,
        Some(Command::Proof {
            command: cli::FinishCommand::Finish { olean },
        }) => report::finish(olean).await,
        Some(Command::Model {
            command: cli::ModelCommand::Bind { module, decl },
        }) => report::bind(module, decl).await,
        Some(Command::Model {
            command: cli::ModelCommand::Compare { original, expanded },
        }) => {
            let result = compare::match_files(&original, &expanded)?;
            serde_json::to_writer(std::io::stdout().lock(), &result)?;
            Ok(0)
        }
        Some(Command::Install {
            no_modify_path,
            shell,
        }) => {
            install::install(no_modify_path, shell)?;
            Ok(0)
        }
        Some(Command::Uninstall) => {
            install::uninstall()?;
            Ok(0)
        }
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
                Ok(uv) => {
                    println!(
                        "uv             {} ({})",
                        bootstrap::uv_version(&uv).await?,
                        uv.display()
                    );
                    match package::Python::installed(uv) {
                        Ok(_) => println!("Python env     ready"),
                        Err(error) => println!("Python env     {error:#}"),
                    }
                }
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

async fn start(mut args: SolveArgs, device_auth: bool) -> Result<u8> {
    // Keep the example available from any working directory. Never use a file
    // named first.mps in the caller's directory unless explicitly requested.
    let example;
    if let Some(path) = &args.mps {
        ensure!(path.is_file(), "No model file at {}", path.display());
    } else {
        example = tempfile::tempdir()?;
        let path = example.path().join("first.mps");
        std::fs::write(&path, include_bytes!("../../../examples/first.mps"))?;
        args.mps = Some(path);
        eprintln!("Using the bundled first.mps example. Expected objective 4.");
    }
    // Validate options before approving downloads or asking for authentication.
    let yes = args.yes;
    let config = Settings::load()?.resolve(args)?;
    eprintln!(
        "Live solve · remote inference may use account quota. Model data and tool output may enter the agent context."
    );
    launch(config, yes, Some(device_auth)).await
}

async fn solve(args: SolveArgs) -> Result<u8> {
    let yes = args.yes;
    launch(Settings::load()?.resolve(args)?, yes, None).await
}

async fn launch(mut config: config::SolveConfig, yes: bool, start: Option<bool>) -> Result<u8> {
    let metadata =
        std::fs::metadata(&config.mps).with_context(|| format!("open {}", config.mps.display()))?;
    ensure!(
        metadata.is_file(),
        "the MPS path must refer to a regular file"
    );
    if let Some(path) = &config.output {
        session::check_export(&config.mps, path)?;
    }
    if start.is_some() {
        eprintln!("[1/3] Checking the solver, Python and Lean");
        bootstrap::quick_setup(yes).await?;
    }
    let python = bootstrap::prepare_solve(&mut config, yes).await?;
    let backend = config.settings.solver.backend;
    let (worker, codex) = tokio::try_join!(
        backend::Worker::probe_selected(backend, config.local_solvers.get(backend.name())),
        agent::auth::Installation::locate(),
    )?;
    if let Some(device_auth) = start {
        use std::io::IsTerminal;
        eprintln!("[2/3] Checking Codex sign-in");
        if !codex.authenticated().await? {
            ensure!(
                std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
                "AUTH_REQUIRED: run {0} login in a terminal and rerun {0} start",
                tui::command_name()
            );
            codex
                .login(
                    false,
                    device_auth || std::env::var_os("SSH_CONNECTION").is_some(),
                )
                .await?;
        }
        eprintln!("[3/3] Starting the solve");
    } else {
        codex.require_login(config.settings.ui.enabled).await?;
    }
    let format = config.format;
    let requested_cancel = CancellationToken::new();
    let signal = tokio::spawn(cancel_on_signal(requested_cancel.clone()));
    let outcome = runtime::solve(config, worker, codex, python, requested_cancel).await;
    signal.abort();
    let outcome = outcome?;
    if let Some(error) = &outcome.export_error {
        eprintln!(
            "rift: --output copy failed for session {} ({error:#}). Primary result saved at {}",
            outcome.result.session_id,
            outcome.root.join("result.json").display()
        );
    }
    match format {
        Format::Json => {
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            serde_json::to_writer_pretty(&mut stdout, &outcome.result)?;
            writeln!(stdout)?;
        }
        Format::Jsonl => {}
        Format::Text => {
            let r = &outcome.result;
            tui::print_outcome(r);
            if r.no_verify {
                println!("--no-verify · formal verification off, MIPLIB solution checks on");
            }
            if let Some(trust) = r.termination.trust {
                println!(
                    "trust {}",
                    serde_json::to_value(trust)?.as_str().unwrap_or_default()
                );
            }
            println!("{}", outcome.root.join("result.json").display());
        }
    }
    Ok(solve_exit_code(
        outcome.result.status,
        outcome.export_error.is_some(),
    ))
}

fn solve_exit_code(status: TerminationReason, export_failed: bool) -> u8 {
    match status {
        TerminationReason::Cancelled => 130,
        TerminationReason::Inconsistent | TerminationReason::Error => 2,
        _ if export_failed => 1,
        _ => 0,
    }
}

#[test]
fn export_failure_preserves_cancellation_and_error_codes() {
    use TerminationReason::*;
    assert_eq!(solve_exit_code(Cancelled, true), 130);
    assert_eq!(solve_exit_code(Inconsistent, true), 2);
    assert_eq!(solve_exit_code(Error, true), 2);
    assert_eq!(solve_exit_code(Optimal, true), 1);
    assert_eq!(solve_exit_code(TimeLimit, false), 0);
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
