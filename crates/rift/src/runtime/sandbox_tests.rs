//! Real-Codex checks that the Adaptive sandbox isolates files, network and
//! the report socket. They run locally and in CI, never for users.

use super::{
    Clock, EventSink,
    resources::{Resources, Role},
};
use crate::{
    agent::{Environment, auth::Installation},
    artifact::ArtifactStore,
    ipc::ReportSocket,
    session::SessionPaths,
};
use anyhow::{Context, Result};
use rift_core::{
    ModelId, SessionId, bounds::ObjectiveSense, controller::Controller, state::ControllerConfig,
};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

enum SandboxFixture {
    #[cfg(target_os = "linux")]
    LinuxTools(PathBuf),
    Online,
    ResearchPackages,
    OpenPackages,
    Lean,
}

async fn probe_sandbox() -> Result<()> {
    probe_sandbox_inner(None).await
}

async fn probe_sandbox_inner(fixture: Option<SandboxFixture>) -> Result<()> {
    use clap::Parser;
    let temp = tempfile::tempdir_in("/tmp")?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, false)?;
    let model_path = paths.model();
    std::fs::write(
        &model_path,
        b"NAME RIFT_PROBE\nROWS\n N OBJ\nCOLUMNS\n X OBJ 1\nENDATA\n",
    )?;
    let (backends, network, backend) = match fixture.as_ref() {
        Some(SandboxFixture::OpenPackages | SandboxFixture::Lean) => ("open", "off", "highs"),
        Some(SandboxFixture::Online) => ("all", "on", "copt"),
        Some(SandboxFixture::ResearchPackages) => ("baseline-only", "off", "highs"),
        #[cfg(target_os = "linux")]
        Some(SandboxFixture::LinuxTools(_)) => ("baseline-only", "off", "highs"),
        None => ("baseline-only", "off", "copt"),
    };
    let args = [
        "rift",
        model_path
            .to_str()
            .context("probe model path is not UTF-8")?,
        "--backend",
        backend,
        "--agent-backends",
        backends,
        "--network",
        network,
        "--no-tui",
    ];
    let args = crate::cli::Cli::try_parse_from(args)?;
    let mut config = crate::config::Settings::default().resolve(args.solve)?;
    // Setup skips the managed CLI when it finds a compatible local HiGHS.
    let highs = crate::config::Backend::Highs;
    if config
        .settings
        .adaptive
        .backends
        .allows(highs.name(), config.settings.solver.backend)
        && let Some(local) = crate::backend::discover(highs).await?
    {
        config.local_solvers.insert(highs.name(), local);
    }
    config.settings.solver.no_verify = !matches!(fixture, Some(SandboxFixture::Lean));
    let config = Arc::new(config);
    let model_id = ModelId::of(&std::fs::read(&model_path)?);
    let install = Installation::locate_in(temp.path().join("codex")).await?;
    let mock_auth = install.home.join("mock-auth.json");
    let journal = paths.root.join("events.jsonl");
    std::fs::write(&mock_auth, b"{}")?;
    std::fs::write(&journal, b"sandbox fixture\n")?;
    let cancel = CancellationToken::new();
    let _stop = cancel.clone().drop_guard();
    let resources = Resources::prepare(id, config.budget)?;
    let controller = Controller::new(
        id,
        ControllerConfig {
            no_baseline: false,
            no_verify: false,
            model_id,
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: config.gap_limit,
            time_limit_ms: 10_000,
        },
    )?;
    let (_snapshots, view) = watch::channel(controller.snapshot().clone());
    let (sink, _inbox) = EventSink::channel(Clock::start(Duration::from_secs(10)), 8);
    let (mut socket, mut bindings) = ReportSocket::bind()?;
    let solves = socket.enable_solves();
    #[cfg(target_os = "linux")]
    let relay = crate::ipc_relay::Relay::create(paths.report_mailbox(), socket.path().to_owned())?;
    let python = crate::package::Python::installed(crate::bootstrap::local_uv().await?)?;
    let venv_config = python.prefix()?.join("pyvenv.cfg");
    let mut startup_tasks = tokio::task::JoinSet::new();
    let environment = super::Startup::start(
        &mut startup_tasks,
        paths.clone(),
        config.clone(),
        socket.path().to_owned(),
        python,
        cancel.clone(),
    )
    .ready(&config, model_id)
    .await?;
    assert_eq!(
        environment
            .allowed_backends
            .iter()
            .any(|backend| backend.name == "highs"
                && backend
                    .interfaces
                    .iter()
                    .any(|name| name.starts_with("python:highspy"))),
        config
            .settings
            .adaptive
            .backends
            .allows("highs", config.settings.solver.backend)
    );
    assert!(!environment.tools_root.join(".venv").exists());
    assert!(!environment.tools_root.join("wheelhouse").exists());
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts)?);
    let solver = environment.replay(id)?.map(|replay| {
        let stop = cancel.clone();
        let resources = resources.clone();
        let sink = sink.clone();
        let (_, idle) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            tokio::select! {
                _ = stop.cancelled() => {}
                _ = replay.run_solvers(solves, resources, idle, &sink) => {}
            }
        })
    });
    let ipc = tokio::spawn(socket.serve(model_id, artifacts, sink, view, cancel.clone()));
    #[cfg(target_os = "linux")]
    let relay = tokio::spawn(relay.serve(cancel.clone()));
    let mut command = environment.command(&install)?;
    command.env("RIFT_DOCTOR_PRIVATE", "sandbox fixture");
    let client = crate::agent::codex::Client::start(
        command,
        &paths.adaptive.join("transcript.jsonl"),
        &paths.adaptive.join("stderr.log"),
        &resources,
        Role::Adaptive,
    )
    .await?;
    let verified = async {
        client.initialize().await?;
        {
            let effective = client
                .request(
                    "config/read",
                    serde_json::json!({"cwd": paths.workspace, "includeLayers": false}),
                )
                .await?;
            let expected = if network == "on" { "live" } else { "disabled" };
            anyhow::ensure!(
                effective["config"]["web_search"].as_str() == Some(expected),
                "Codex Web Search must be {expected} with network policy {network}"
            );
        }
        environment.check_isolation(&client, &paths).await?;
        environment
            .probe(
                &client,
                &[
                    "sandbox-probe",
                    "write",
                    venv_config
                        .to_str()
                        .context("Python environment path is not UTF-8")?,
                ],
                false,
            )
            .await?;
        for (operation, path) in [("read", mock_auth), ("write", journal)] {
            let path = path.to_str().context("probe path is not UTF-8")?;
            environment
                .probe(&client, &["sandbox-probe", operation, path], false)
                .await?;
        }
        environment
            .probe(
                &client,
                &["sandbox-probe", "env-unset", "RIFT_DOCTOR_PRIVATE"],
                true,
            )
            .await?;
        match fixture.as_ref() {
            #[cfg(target_os = "linux")]
            Some(SandboxFixture::LinuxTools(unapproved)) => {
                probe_linux_toolchain(&environment, &client, unapproved).await?;
            }
            Some(SandboxFixture::ResearchPackages) => {
                probe_research_packages(&environment, &client).await?;
            }
            Some(SandboxFixture::OpenPackages) => {
                probe_open_packages(&environment, &client).await?;
            }
            Some(SandboxFixture::Lean) => {
                let _imports = environment.start_imports(&resources)?;
                environment.probe_command_until(&client, Path::new("/bin/sh"), &["-ec", r#"
                    test -s "$RIFT_API/README.md"
                    python -c 'import highspy, os; h = highspy.Highs(); h.silent(); assert h.readModel(os.environ["RIFT_SOURCE"]) == highspy.HighsStatus.kOk; h.run(); assert h.getObjectiveValue() == 0'
                    for name in BaseModel Proof Solve; do cat "$RIFT_API/$name.lean" > "$name.lean"; done
                    test -w BaseModel.lean
                    lean -o BaseModel.olean BaseModel.lean
                    lean Proof.lean
                    printf 'import RIFT\nimport Mathlib.Data.Nat.Prime.Basic\n#check RIFT.Relaxation.transferLowerBound\n#check RIFT.Relaxation.transferInfeasible\n' | lean --stdin
                    test ! -e .rift-solves
                    lean --run Solve.lean highs &
                    highs_pid=$!
                    lean --run Solve.lean cp-sat
                    wait "$highs_pid"
                    test ! -e .rift-solves
                    for receipt in "$RIFT_SOLVER_SERVICE"/*/receipt.json; do
                        test -s "$receipt"
                        if (echo corrupted > "$receipt"); then exit 1; fi
                    done
                    rift model bind --module BaseModel --decl baseModel
                "#], true, 180_000).await?;
                let binding = tokio::time::timeout(Duration::from_secs(3), bindings.recv())
                    .await?.context("model submission did not reach the host")?;
                anyhow::ensure!(binding.module == "BaseModel" && binding.declaration == "baseModel");
                anyhow::ensure!(std::fs::read_dir(environment.tools_root.join("solves"))?.count() == 2);
                for path in [environment.tools_root.join("solver.py"), environment.tools_root.join("lean/RIFT.olean"), environment.tools_root.join("api/README.md")] {
                    environment.probe(&client, &["sandbox-probe", "write", path.to_str().unwrap()], false).await?;
                }
                let private = paths.bindings.join("receipt.json");
                std::fs::write(&private, "{}")?;
                environment.probe(&client, &["sandbox-probe", "read", private.to_str().unwrap()], false).await?;
            }
            None => {
                environment.probe_command_until(&client, Path::new("/bin/sh"), &["-ec", r#"
                    python -c 'import sys, os, importlib.util; assert sys.prefix == os.environ["VIRTUAL_ENV"]; assert importlib.util.find_spec("highspy") is not None'
                "#], true, 15_000).await?;
            }
            Some(SandboxFixture::Online) => {}
        }
        Ok(())
    }
    .await;
    let stopped = client.stop().await;
    cancel.cancel();
    ipc.await?;
    if let Some(service) = solver {
        service.await?;
    }
    #[cfg(target_os = "linux")]
    relay.await?;
    let verified = verified.and(stopped);
    if fixture.is_some()
        && verified.is_err()
        && let Ok(stderr) = std::fs::read_to_string(paths.adaptive.join("stderr.log"))
    {
        eprintln!("Sandbox fixture App Server stderr\n{stderr}");
    }
    verified
}

async fn probe_research_packages(
    environment: &Environment,
    client: &crate::agent::codex::Client,
) -> Result<()> {
    environment
        .probe_command_until(
            client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                r#"
python -c 'import highspy, numpy, ortools; from importlib.util import find_spec; assert find_spec("pyscipopt") is None; assert find_spec("pip") is None'
"#,
            ],
            true,
            90_000,
        )
        .await
}

async fn probe_open_packages(
    environment: &Environment,
    client: &crate::agent::codex::Client,
) -> Result<()> {
    environment
        .probe_command_until(
            client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                r#"
test -z "${LD_LIBRARY_PATH:-}"
bash -c 'test -n "$BASH_VERSION"'
python -c 'import os, sys; assert sys.prefix == os.environ["VIRTUAL_ENV"]'
test ! -e highs-source
highs --version | grep -F '1.16.1'
uv pip list | grep -F highspy
uv run --no-sync python -c 'import highspy, os, sys; assert sys.prefix == os.environ["VIRTUAL_ENV"]'
python -c "$1"
"#,
                "offline-toolkit",
                include_str!("../../tests/offline_toolkit.py"),
            ],
            true,
            120_000,
        )
        .await
}

#[cfg(target_os = "linux")]
async fn probe_linux_toolchain(
    environment: &Environment,
    client: &crate::agent::codex::Client,
    unapproved: &Path,
) -> Result<()> {
    let path = unapproved.to_str().context("probe path is not UTF-8")?;
    environment
        .probe(client, &["sandbox-probe", "read", path], false)
        .await?;
    environment
        .probe_command(client, unapproved, &[], false)
        .await?;
    environment
        .probe_command(
            client,
            Path::new("/usr/bin/python3"),
            &[
                "-I",
                "-c",
                "import ctypes, sqlite3, ssl; import importlib.util; assert importlib.util.find_spec('rift_private_test_fixture') is None",
            ],
            true,
        )
        .await?;
    environment
        .probe_command_until(
            client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                r#"
cat > sandbox-test.cpp <<'CPP'
#include <iostream>
int main() { std::cout << "RIFT compiler fixture\n"; }
CPP
cat > CMakeLists.txt <<'CMAKE'
cmake_minimum_required(VERSION 3.16)
project(RiftProbe LANGUAGES CXX)
add_executable(sandbox-test sandbox-test.cpp)
CMAKE
if ! cmake -S . -B build > cmake.log 2>&1; then
    grep -Ei 'fatal error|not found|cannot|no such file|permission denied|error:' cmake.log | tail -4 >&2
    exit 1
fi
cmake --build build
./build/sandbox-test
"#,
            ],
            true,
            15_000,
        )
        .await?;
    let bin = environment
        .report
        .parent()
        .context("directory containing report tool")?;
    environment
        .probe_command(client, &bin.join("highs"), &["--version"], true)
        .await?;
    environment
        .probe_command(
            client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                "python -c 'import networkx; assert networkx.path_graph(3).number_of_nodes() == 3'",
            ],
            true,
        )
        .await
}

#[tokio::test]
#[ignore = "requires the pinned real Codex binary and OS sandbox support"]
async fn real_codex_enforces_filesystem_network_and_report_socket() -> Result<()> {
    probe_sandbox().await?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires Codex, Linux tools, the locked wheel cache and a harmless unapproved executable fixture"]
async fn real_codex_uses_only_granted_linux_tools() -> Result<()> {
    let fixture = std::env::var_os("RIFT_TEST_UNAPPROVED_TOOL")
        .context("set RIFT_TEST_UNAPPROVED_TOOL to the system fixture")?;
    let fixture = std::path::PathBuf::from(fixture);
    anyhow::ensure!(
        fixture.is_absolute() && fixture.is_file(),
        "invalid test fixture"
    );
    probe_sandbox_inner(Some(SandboxFixture::LinuxTools(fixture))).await
}

#[tokio::test]
#[ignore = "requires the pinned Codex binary, platform sandbox and the locked wheel cache"]
async fn real_codex_reuses_the_shared_python_environment() -> Result<()> {
    probe_sandbox_inner(Some(SandboxFixture::ResearchPackages)).await?;
    eprintln!("The adaptive environment uses the locked HiGHS wheel");
    probe_sandbox_inner(Some(SandboxFixture::OpenPackages)).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires the pinned Codex binary and platform sandbox"]
async fn real_codex_starts_online_sessions_with_live_search() -> Result<()> {
    probe_sandbox_inner(Some(SandboxFixture::Online)).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires Codex, the platform sandbox, Lean with Mathlib and locked wheels"]
async fn real_codex_uses_the_staged_lean_library_and_fixed_adapters() -> Result<()> {
    probe_sandbox_inner(Some(SandboxFixture::Lean)).await
}
