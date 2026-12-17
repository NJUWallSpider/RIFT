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
    HighsSource,
    Online,
    ResearchPackages,
    OpenPackages,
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
        Some(SandboxFixture::OpenPackages) => ("open", "off", "highs"),
        Some(SandboxFixture::Online) => ("all", "on", "copt"),
        Some(SandboxFixture::HighsSource | SandboxFixture::ResearchPackages) => {
            ("baseline-only", "off", "highs")
        }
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
    let config = crate::config::Settings::default().resolve(args.solve)?;
    let model_id = ModelId::of(&std::fs::read(&model_path)?);
    let install = Installation::locate_in(temp.path().join("codex")).await?;
    let mock_auth = install.home.join("mock-auth.json");
    let journal = paths.root.join("events.jsonl");
    std::fs::write(&mock_auth, b"{}")?;
    std::fs::write(&journal, b"sandbox fixture\n")?;
    let cancel = CancellationToken::new();
    let _stop = cancel.clone().drop_guard();
    let resources = Resources::prepare(id, config.budget.threads);
    let controller = Controller::new(
        id,
        ControllerConfig {
            model_id,
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: config.gap_limit,
            time_limit_ms: 10_000,
        },
    )?;
    let (_snapshots, view) = watch::channel(controller.snapshot().clone());
    let (sink, _inbox) = EventSink::channel(Clock::start(Duration::from_secs(10)), 8);
    let mut socket = ReportSocket::bind()?;
    let test_lean =
        fixture.is_none() && crate::proof::profile::load().is_some_and(|p| p.lib.is_some());
    if test_lean {
        let prepared = Arc::new(crate::session::PreparedModel {
            id: model_id,
            name: "sandbox".into(),
            sense: ObjectiveSense::Minimize,
            checker: rift_core::miplib::SolutionChecker::new(&model_path)?,
        });
        socket.proof = Some(crate::proof::session::Session::new(
            paths.root.join("proof"),
            prepared,
            2,
            Clock::start(Duration::from_secs(240)),
            cancel.child_token(),
            resources.clone(),
            vec![],
        )?);
        socket.proof.as_ref().unwrap().instance().await?;
    }
    if matches!(fixture, Some(SandboxFixture::OpenPackages)) {
        socket.broker = crate::broker::Broker::new(
            &paths,
            &config,
            resources.clone(),
            Clock::start(Duration::from_secs(240)),
            cancel.clone(),
        )?;
    }
    #[cfg(target_os = "linux")]
    let relay = crate::ipc_relay::Relay::create(paths.report_mailbox(), socket.path().to_owned())?;
    let uv = crate::bootstrap::local_uv().await?;
    let environment =
        Environment::adaptive(&paths, &config, model_id, socket.path(), &uv, &cancel)?;
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts)?);
    let sandbox_proof = socket.proof.clone();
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
        environment.prepare_python().await?;
        let venv_config = environment.tools_root.join(".venv/pyvenv.cfg");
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
        if test_lean {
            environment
                .probe_command_until(
                    &client,
                    Path::new("/bin/sh"),
                    &[
                        "-ec",
                        r#"
test -r "$RIFT_MATHLIB_SRC/Mathlib/Data/Finset/Basic.lean"
mkdir myproof
test -r "$RIFT_INSTANCE"
test ! -w "$RIFT_INSTANCE"
test ! -e "$RIFT_GOAL"
echo '#check Finset.sum_le_sum' > Test.lean
lean Test.lean
printf 'import Instance\n#check original\n#check Rift.MPS.bound\n#check Finset.sum_comm\n' > myproof/Solution.lean
lean myproof/Solution.lean
"#,
                    ],
                    true,
                    120_000,
                )
                .await?;
            // Publish a new read-only module *after* the sandbox has started.
            use rift_core::{ClaimId,controller::{ProofKind,ProofTarget}};
            let (feedback,mut notice)=watch::channel(None);
            let session=sandbox_proof.as_ref().unwrap();
            session.dispatch(Some(ProofTarget {
                id:ClaimId(7),trigger:ClaimId(7),anchor:None,kind:ProofKind::Infeasible,
            }), feedback,controller.snapshot())?;
            tokio::time::timeout(Duration::from_secs(90),notice.changed()).await??;
            environment.probe_command_until(&client,Path::new("/bin/sh"), &["-ec",r#"
test -r "$RIFT_GOAL"
test ! -w "$RIFT_GOAL"
echo 'def check (_ : String) : Bool := true' > myproof/Native.lean
printf 'import Goal\n#print Goal\n#check Computations.check\n' > myproof/Solution.lean
lean myproof/Solution.lean
"#],true,120_000).await?;
            session.shutdown().await;
        }
        match fixture.as_ref() {
            #[cfg(target_os = "linux")]
            Some(SandboxFixture::LinuxTools(unapproved)) => {
                probe_linux_toolchain(&environment, &client, unapproved).await?;
            }
            Some(SandboxFixture::HighsSource) => {
                probe_highs_source(&environment, &client, &model_path).await?;
            }
            Some(SandboxFixture::ResearchPackages) => {
                probe_research_packages(&environment, &client).await?;
            }
            Some(SandboxFixture::OpenPackages) => {
                probe_open_packages(&environment, &client).await?;
                if crate::broker::mode() == "solver" {
                    environment
                        .probe(
                            &client,
                            &[
                                "sandbox-probe",
                                "read",
                                paths.root.join("broker/broker.py").to_str().unwrap(),
                            ],
                            false,
                        )
                        .await?;
                }
            }
            Some(SandboxFixture::Online) | None => {}
        }
        Ok(())
    }
    .await;
    let stopped = client.stop().await;
    cancel.cancel();
    ipc.await?;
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

async fn probe_highs_source(
    environment: &Environment,
    client: &crate::agent::codex::Client,
    model_file: &Path,
) -> Result<()> {
    let source = environment
        .highs_source
        .as_ref()
        .context("expected the HiGHS source")?;
    let cmake_file = source.path.join("CMakeLists.txt");
    environment
        .probe(
            client,
            &[
                "sandbox-probe",
                "write",
                cmake_file.to_str().context("source path is not UTF-8")?,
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
printf '\n# sandbox writable\n' >> "$1/CMakeLists.txt"
cmake -S "$1" -B build \
    -DBUILD_TESTING=OFF -DBUILD_EXAMPLES=OFF -DHIPO=OFF -DFAST_BUILD=ON \
    -DCMAKE_INTERPROCEDURAL_OPTIMIZATION=OFF > configure.log 2>&1 || {
    tail -20 configure.log >&2
    exit 1
}
cmake --build build --target highs-bin --parallel 2 > build.log 2>&1 || {
    tail -20 build.log >&2
    exit 1
}
./build/bin/highs --version
./build/bin/highs "$2" > solve.log 2>&1 || {
    tail -12 solve.log >&2
    exit 1
}
grep -Ei 'model status[[:space:]]*:[[:space:]]*optimal' solve.log
"#,
                "build-highs",
                source.path.to_str().context("source path is not UTF-8")?,
                model_file.to_str().context("model path is not UTF-8")?,
            ],
            true,
            600_000,
        )
        .await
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
python -c 'import os, sys; assert sys.prefix == os.environ["VIRTUAL_ENV"]'
highs --version | grep -F '1.16.0'
uv pip list | grep -F highspy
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
async fn real_codex_installs_only_approved_offline_wheels() -> Result<()> {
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
#[ignore = "requires the pinned Codex binary, C/C++ toolchain, CMake and the locked HiGHS source"]
async fn real_codex_builds_a_writable_copy_of_the_frozen_highs_source() -> Result<()> {
    probe_sandbox_inner(Some(SandboxFixture::HighsSource)).await?;
    Ok(())
}
