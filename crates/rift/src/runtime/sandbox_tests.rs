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
    let socket = ReportSocket::bind()?;
    #[cfg(target_os = "linux")]
    let relay = crate::ipc_relay::Relay::create(paths.report_mailbox(), socket.path().to_owned())?;
    let uv = crate::bootstrap::local_uv().await?;
    let environment =
        Environment::adaptive(&paths, &config, model_id, socket.path(), &uv, &cancel)?;
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts)?);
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
#[ignore = "requires a real Codex sandbox, the VERIFT deployment and locked RIFT wheels"]
async fn real_codex_proof_skill_and_one_way_access() -> Result<()> {
    probe_managed_solvers(ManagedProbe::Full).await
}

#[tokio::test]
#[ignore = "requires RIFT_TEST_SNOWY_MPS, the real Codex sandbox and installed VERIFT"]
async fn real_codex_snowy_broker_reuse() -> Result<()> {
    let input = std::env::var_os("RIFT_TEST_SNOWY_MPS")
        .context("set RIFT_TEST_SNOWY_MPS to neos-4338804-snowy.mps.gz")?;
    probe_managed_solvers(ManagedProbe::Snowy(Path::new(&input))).await
}

#[tokio::test]
#[ignore = "requires a real Codex sandbox and installed VERIFT"]
async fn real_proof_background_warmup() -> Result<()> {
    probe_managed_solvers(ManagedProbe::Lean).await
}

#[tokio::test]
#[ignore = "requires real Codex sandboxes, installed VERIFT and the locked wheels"]
async fn real_codex_shared_ortools() -> Result<()> {
    probe_managed_solvers(ManagedProbe::OrTools).await
}

enum ManagedProbe<'a> {
    Full,
    Snowy(&'a Path),
    Lean,
    OrTools,
}

async fn probe_managed_solvers(probe: ManagedProbe<'_>) -> Result<()> {
    use crate::{agent::codex::Client, verification::Engine};
    use clap::Parser;
    use std::fs;
    let warm_only = matches!(probe, ManagedProbe::Lean);
    let imports = matches!(probe, ManagedProbe::OrTools);
    let snowy = match probe {
        ManagedProbe::Snowy(path) => Some(path),
        _ => None,
    };
    let temp = tempfile::tempdir_in("/tmp")?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, snowy.is_some())?;
    let private = paths.proof_paths()?;
    fs::create_dir(paths.root.join("public"))?;
    let history = paths.root.join("public/adaptive.jsonl");
    fs::write(&history, b"{}\n")?;
    if let Some(input) = snowy {
        fs::copy(input, paths.model())?;
    } else {
        fs::write(
            paths.model(),
            include_bytes!("../../../../examples/first.mps"),
        )?;
    }
    let model = ModelId::of(&fs::read(paths.model())?);
    let args = crate::cli::Cli::try_parse_from([
        "rift",
        paths.model().to_str().unwrap(),
        "--agent-backends",
        "open",
        "--network",
        "off",
        "--no-tui",
    ])?;
    let config = crate::config::Settings::default().resolve(args.solve)?;
    let resources = Resources::prepare(id, if snowy.is_some() { 4 } else { 2 });
    let install = Installation::locate_in(temp.path().join("codex")).await?;
    let state = paths.root.join("private-state");
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(&state)?;
    let secret = state.join("secret");
    fs::write(&secret, "private test marker")?;
    let engine = Engine::load(&config.settings.verification, resources.clone(), state)?;
    let scratch = paths.workspace.join("note");
    fs::write(&scratch, "public")?;
    let goal = private.workspace.join("goal");
    fs::write(&goal, "private")?;
    let uv = crate::bootstrap::local_uv().await?;
    let stop = CancellationToken::new();
    let controller = Controller::new(
        id,
        ControllerConfig {
            model_id: model,
            objective_sense: ObjectiveSense::Minimize,
            relative_gap_limit: config.gap_limit,
            time_limit_ms: 240000,
        },
    )?;
    let (_snapshots, view) = watch::channel(controller.snapshot().clone());
    let (sink, inbox) = EventSink::channel(Clock::start(Duration::from_secs(240)), 8);
    let proof_feed = sink.proof_updates.subscribe();
    EventSink::acknowledge_probes(inbox);
    let broker = Arc::new(crate::broker::Broker::new(
        engine.clone(),
        paths.root.join("broker"),
        &config,
    ));
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts)?);
    let warm_log = paths.root.join("ortools-warmup.json");
    let mut warm = Some(tokio::spawn(
        engine.clone().warm_ortools(warm_log.clone(), stop.clone()),
    ));
    for (is_proof, lane) in [(false, &paths), (true, &private)] {
        if warm_only && !is_proof {
            continue;
        }
        let mut socket = ReportSocket::bind()?;
        #[cfg(target_os = "linux")]
        let relay =
            crate::ipc_relay::Relay::create(lane.report_mailbox(), socket.path().to_owned())?;
        let mut env = Environment::adaptive(lane, &config, model, socket.path(), &uv, &stop)?;
        if is_proof {
            env.proof_access(&paths, &engine)?;
            let service = crate::proof_service::Service::new(
                paths.clone(),
                engine.clone(),
                broker.clone(),
                artifacts.clone(),
                sink.clone(),
                view.clone(),
            );
            if !imports {
                tokio::spawn(service.serve(socket, stop.clone()));
            }
        } else {
            env.use_ortools(&engine)?;
            socket.broker = Some(broker.clone());
            tokio::spawn(socket.serve(
                model,
                artifacts.clone(),
                sink.clone(),
                view.clone(),
                stop.clone(),
            ));
        }
        #[cfg(target_os = "linux")]
        tokio::spawn(relay.serve(stop.clone()));
        env.prepare_python().await?;
        if is_proof {
            env.link_verift()?;
        }
        let client = Client::start(
            env.command(&install)?,
            &lane.adaptive.join("app.log"),
            &lane.adaptive.join("err.log"),
            &resources,
            if is_proof {
                Role::Proof
            } else {
                Role::Adaptive
            },
        )
        .await?;
        client.initialize().await?;
        if let Some(warm) = warm.take() {
            // Only the test waits. The agent can import even if warmup fails.
            warm.await?;
            let report = crate::verification::read(&warm_log)?;
            assert_eq!(report["status"], "ready", "{report}");
            eprintln!("OR-Tools preload {report}");
        }
        env.probe_command_until(
            &client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                r#"python -I - <<'PY'
from pathlib import Path
from time import monotonic
import errno, json, sys
start = monotonic()
from ortools.sat.python import cp_model, cp_model_helper
import ortools
elapsed = monotonic() - start
pkg = Path(ortools.__file__).parent
files = [Path(cp_model_helper.__file__), next((pkg / ".libs").glob("libortools*"))]
if sys.platform == "darwin":
    import numpy._core._multiarray_umath as multiarray, pandas._libs.lib as lib
    files.extend([Path(multiarray.__file__), Path(lib.__file__)])
for f in files:
    try:
        f.open("r+b").close()
    except OSError as e:
        assert e.errno in (errno.EPERM, errno.EACCES, errno.EROFS), e
        continue
    raise AssertionError(f"writable library {f}")
Path("shared.json").write_text(json.dumps([elapsed, *[str(f) for f in files]]))
PY"#,
            ],
            true,
            90_000,
        )
        .await?;
        let shared = crate::verification::read(&lane.workspace.join("shared.json"))?;
        eprintln!("CP-SAT import (Proof={is_proof}) {} s", shared[0]);
        let host = engine.home.join("site").canonicalize()?;
        for f in shared.as_array().unwrap().iter().skip(1) {
            let lib = Path::new(f.as_str().unwrap()).canonicalize()?;
            assert!(lib.starts_with(&host), "private library copy {lib:?}");
        }
        if imports && is_proof {
            client.stop().await?;
            break;
        }
        if warm_only {
            use crate::verification::{Job, Mode, read, snapshot};
            use rift_core::proof::Attempt;
            let shell = Path::new("/bin/sh");
            env.probe_command_until(
                &client,
                shell,
                &[
                    "-ec",
                    r#"
python -I -c 'import verift as v; assert not hasattr(v.Session, "start")'
python -I "$RIFT_VERIFT_SKILL/prepare.py" draft --bound 4 --lp
test "$(cat "$RIFT_LEAN_PROFILE")" = base
printf '%s\n' 'import Verift.Native' 'def main : IO Unit := IO.println true' > Trial.lean
lean -c Trial.c Trial.lean
leanc -O3 Trial.c -o trial
test "$(./trial)" = true
printf '%s\n' '#check List.sum_toFinset' '#check Verift.project_absurd' > Good.lean
lean Good.lean
printf '%s\n' '#check List.sum_ofFn' > Bad.lean
if lean Bad.lean > errors 2>&1; then exit 1; fi
grep 'Unknown constant .*List.sum_ofFn' errors
"#,
                ],
                true,
                30_000,
            )
            .await?;
            // Only the test waits. The agent can already use its frozen job.
            let log = paths.root.join("proof-warmup.jsonl");
            tokio::time::timeout(Duration::from_secs(150), async {
                loop {
                    let rows = fs::read_to_string(&log).unwrap_or_default();
                    if rows.lines().count() >= 2 {
                        for line in rows.lines() {
                            let report: serde_json::Value = serde_json::from_str(line).unwrap();
                            assert_eq!(report["status"], "ready", "{report}");
                        }
                        eprintln!("preload {rows}");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .context("no automatic goal warmup")?;
            env.probe_command_until(
                &client,
                shell,
                &[
                    "-ec",
                    r#"
python -I - <<'PY'
import os, verift as v
from pathlib import Path
m = v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))
case = v.Case.dual_bound(m, 4)
case.bound(case.source, 4, solver="highs-lp-exact", name="relaxation")
proof = v.LeanProof.from_directory("draft/proof")
with v.Session(expected_inputs=v.ExpectedInputs(m), expected_claim=v.Claim.dual_bound(4)) as s:
    job = s.prepare(case)
    unavailable = v.LeanProof.from_sources({"Solution.lean": "import Generated.Spec\n#check List.sum_ofFn\n"})
    error = s.check_lean(job, proof=unavailable)
    assert error.status == "rejected" and "List.sum_ofFn" in error.log_tail, error.summary()
    check = s.check_lean(job, proof=proof)
    assert check.checked and check.reuse == "goal" and "receipt_id" not in check, check.to_dict()
    import time, asyncio
    def eventually(pred):
        for _ in range(160):
            if pred(): return
            time.sleep(0.15)
        raise AssertionError(task.progress())
    task = s.verify_async(job, proof=proof)
    eventually(lambda: task.attempt_id is not None)
    assert task.pause()
    eventually(lambda: task.progress().stage == "paused")
    assert task.resume()
    eventually(lambda: task.progress().stage != "paused")
    assert task.cancel()
    assert task.result().status == "unverified"
    task = s.verify_async(job, proof=proof)
    async def wait():
        return await task
    result = asyncio.run(wait()).require_accepted()
    assert result.rift_attempt == task.attempt_id
    assert not result.cache_hit and result.reuse == "goal", result.summary()
PY
echo '-- distinct proof for Controller' >> draft/proof/Solution.lean
"#,
                ],
                true,
                180_000,
            )
            .await?;
            let rows = proof_feed.borrow().since(&mut 0);
            assert!(
                rows.iter()
                    .any(|e| e["lean_error"]["file"] == "Solution.lean"
                        && e["lean_error"]["line"] == 2
                        && e["lean_error"]["message"]
                            .as_str()
                            .is_some_and(|m| m.contains("List.sum_ofFn"))),
                "{rows:?}"
            );
            let draft = private.workspace.join("draft");
            let (file, _, digest) = snapshot::pack(&draft.join("case"), &draft.join("proof"))?;
            let path = paths.root.join("submitted");
            snapshot::unpack(file, &path, digest)?;
            let job = Job {
                model: paths.model(),
                id: model,
                sense: ObjectiveSense::Minimize,
                requested: Some("4".into()),
                attempt: Attempt {
                    id: "A1".into(),
                    goal: 1,
                    snapshot: digest,
                },
            };
            let accepted = engine
                .verify(&job, &paths.root, Mode::Verify(&path))
                .await?;
            let report = read(&paths.root.join(accepted.receipt))?;
            assert_eq!(report["reuse"], "goal");
            assert_eq!(report["cache_hit"], false);
            assert_eq!(fs::read_to_string(log)?.lines().count(), 2);
            client.stop().await?;
            break;
        }
        #[cfg(target_os = "macos")]
        env.probe_command(
            &client,
            Path::new("/bin/zsh"),
            &[
                "-ec",
                r#"cat > probe.py <<'PY'
print("ready")
PY
test "$(python probe.py)" = ready"#,
            ],
            true,
        )
        .await?;
        let probe = if snowy.is_some() {
            include_str!("../broker/probe_snowy.py")
        } else if is_proof {
            include_str!("../broker/probe_proof.py")
        } else {
            include_str!("../broker/probe_adaptive.py")
        };
        fs::write(lane.workspace.join("probe_broker.py"), probe)?;
        env.probe_command_until(
            &client,
            Path::new("/bin/sh"),
            &["-ec", "python -I probe_broker.py"],
            true,
            240_000,
        )
        .await?;
        if snowy.is_some() || imports {
            if is_proof {
                eprintln!(
                    "Snowy {}",
                    fs::read_to_string(lane.workspace.join("reuse.json"))?
                );
            }
            client.stop().await?;
            continue;
        }
        let shell = Path::new("/bin/sh");
        for p in [
            &secret,
            &private.root.join("capabilities.json"),
            &install.home.join("auth.json"),
        ] {
            if !p.exists() {
                fs::write(p, "private test marker")?;
            }
            env.probe_command(
                &client,
                shell,
                &["-c", "cat \"$1\"", "sh", p.to_str().unwrap()],
                false,
            )
            .await?;
        }
        if is_proof {
            env.probe_command_until(
                &client,
                shell,
                &[
                    "-ec",
                    r#"
cat > Test.lean <<'LEAN'
-- This scratch file has no imports.
#check Verift.project_absurd
#check List.sum_toFinset
#check Rat.cast_le
#check Rat.cast_nonneg
#check Rat.cast_div
LEAN
lean Test.lean
# Explicit imports retain normal Lean scope and diagnostic positions.
printf '%s\n' 'import Init' '#check Verift.CP.NoOverlap2D.area' > Explicit.lean
if lean Explicit.lean > errors 2>&1; then exit 1; fi
grep 'Explicit.lean:2:' errors
printf '%s\n' 'import Verift.CP' 'open Verift.CP' '#check NoOverlap2D.cumulativeX' '#check NoOverlap2D.area' '#check floor_precedence' > Explicit.lean
lean Explicit.lean
"#,
                ],
                true,
                180_000,
            )
            .await?;
            for p in [&scratch, &history] {
                env.probe_command(
                    &client,
                    shell,
                    &["-c", "cat \"$1\"", "sh", p.to_str().unwrap()],
                    true,
                )
                .await?;
                env.probe_command(
                    &client,
                    shell,
                    &["-c", "echo x >> \"$1\"", "sh", p.to_str().unwrap()],
                    false,
                )
                .await?;
            }
            env.probe_command_until(
                &client,
                shell,
                &[
                    "-ec",
                    r#"
test -n "$RIFT_VERIFT_SKILL"
test -r "$RIFT_VERIFT_SKILL/SKILL.md"
test -r "$RIFT_VERIFT_SKILL/references/dual-bound.md"
test -f "$RIFT_SOURCE"
rift-proof --help | grep resume
if rift-proof submit --help >/dev/null 2>&1; then exit 1; fi
if rift-proof draft --help >/dev/null 2>&1; then exit 1; fi
lean --version
python -I -c 'import verift as v; assert v.__version__=="0.3.0"'
python -I "$RIFT_VERIFT_SKILL/prepare.py" draft --bound 4 --lp
test -f draft/case/case.json
test -f draft/proof/Solution.lean
python -I - <<'PY'
import os
from pathlib import Path
import verift as v
# No local package checkout or usable local Lean toolchain for either API.
os.environ.pop("VERIFT_PACKAGES", None)
os.environ["VERIFT_LEAN_PREFIX"] = "/nonexistent"
source = v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))
case = v.Case.dual_bound(source, "4")
case.bound(case.source, "4", solver="highs-lp-exact", name="relaxation")
with v.Session(expected_inputs=v.ExpectedInputs(source), expected_claim=v.Claim.dual_bound("4")) as session:
    job = session.prepare(case)
    bad = v.LeanProof.from_sources({"Solution.lean":"import Generated.Spec\nexample : False := True.intro\n"})
    error = session.check_lean_async(job, proof=bad).result()
    assert error.status == "rejected" and "Solution.lean:2" in error.log_tail, error.summary()
    proof = v.LeanProof.from_directory("draft/proof")
    report = session.check_lean(job, proof=proof)
    assert isinstance(report, v.LeanCheckReport) and report.checked, report.summary()
    assert report.rift_draft != error.rift_draft and report.statement_id == job.statement_id
    assert report.network is False and "receipt_id" not in report and "bundle" not in report
    assert "validation" not in report and "accepted" not in report
PY
verift --json verify --case draft/case/case.json --proof-dir draft/proof --out cold.json 1>&2
verift --json prepare --case draft/case/case.json --out sealed >/dev/null
verift --reuse only verify --job sealed --out warm.json --proof-dir draft/proof 1>&2
python -I - <<'PY'
import json, os, runpy
from pathlib import Path
import verift as v
cold, warm = [json.loads(Path(p).read_bytes()) for p in ("cold.json","warm.json")]
assert cold["status"] == "accepted" and not cold["cache_hit"] and cold["rift_attempt"]
assert warm["cache_hit"] and warm["fact_hits"] == 1 and warm["metrics"]["solver_run_us"] == 0
assert warm["rift_attempt"] != cold["rift_attempt"] and Path(warm["bundle"],"bundle.json").is_file()
source = v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))
case = v.Case.dual_bound(source, "4")
case.bound(case.source, "4", solver="highs-lp-exact", name="relaxation")
expected, claim, policy = v.ExpectedInputs(source), v.Claim.dual_bound("4"), v.TrustPolicy()
with v.Session(expected_inputs=expected, expected_claim=claim, policy=policy) as session:
    proof = v.LeanProof.from_directory("draft/proof")
    result = session.verify(session.prepare(case), proof=proof, reuse="only")
    result.require_accepted()
    result.require_inputs(expected)
    result.require_claim(claim)
    result.require_policy(policy)
    assert result.cache_hit and result.rift_attempt and result.fact_hits == 1
    result.export("sdk")
assert Path("sdk/bundle/bundle.json").is_file()
for name in ("cover", "schedule", "packing", "slack", "native"):
    root = Path(os.environ["RIFT_VERIFT_SKILL"])/"assets"/name
    case, expected = runpy.run_path(str(root/"prove.py"))["build"]()
    with v.Session(expected_inputs=expected, policy=v.TrustPolicy(native=name == "native")) as s:
        job = s.prepare(case)
        assert job.binding_status == "matched" and job.goal_text
        job.export_json(name)
        assert v.LeanProof.from_directory(root/"proof").sources
PY
"#,
                ],
                true,
                420_000,
            )
            .await?;
            env.probe_command(
                &client,
                shell,
                &["-c", "echo x > \"$RIFT_DRAFT_RECEIPTS/forged.json\""],
                false,
            )
            .await?;
            env.probe_command(
                &client,
                shell,
                &["-c", "echo x >> \"$RIFT_VERIFT_SKILL/SKILL.md\""],
                false,
            )
            .await?;
        } else {
            env.probe_command(
                &client,
                shell,
                &["-c", "cat \"$1\"", "sh", goal.to_str().unwrap()],
                false,
            )
            .await?;
            env.probe_command(
                &client,
                shell,
                &[
                    "-c",
                    "test -z \"$RIFT_VERIFT_SKILL\" && ! command -v rift-proof",
                ],
                true,
            )
            .await?;
        }
        client.stop().await?;
    }
    stop.cancel();
    Ok(())
}
