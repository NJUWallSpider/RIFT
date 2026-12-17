//! Local end-to-end tests. No Codex credentials, network, or agent session.
use super::*;
use crate::broker::Broker;
use clap::Parser;
use std::{fs, os::unix::fs::symlink, path::Path};

async fn probe(snowy: bool) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, snowy)?;
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let input = if snowy {
        PathBuf::from(std::env::var("RIFT_TEST_SNOWY_MPS")?)
    } else {
        repo.join("examples/first.mps")
    };
    fs::copy(input, paths.model())?;
    let model = rift_core::ModelId::of(&fs::read(paths.model())?);
    let args = crate::cli::Cli::try_parse_from([
        "rift",
        paths.model().to_str().unwrap(),
        "--threads",
        "4",
    ])?;
    let config = crate::config::Settings::default().resolve(args.solve)?;
    let tools = paths.root.join("tools");
    fs::create_dir(&tools)?;
    let python = PathBuf::from(std::env::var("RIFT_SOLVER_PYTHON")?);
    symlink(
        python.parent().unwrap().parent().unwrap(),
        tools.join(".venv"),
    )?;
    fs::write(
        tools.join("rift_broker.py"),
        include_bytes!("../../src/broker/rift_broker.py"),
    )?;
    fs::write(
        tools.join("rift_broker.pth"),
        "import rift_broker; rift_broker.install()\n",
    )?;
    let cancel = CancellationToken::new();
    let clock = Clock::start(Duration::from_secs(480));
    let broker = Broker::new(
        &paths,
        &config,
        Resources::prepare(id, 4),
        clock,
        cancel.clone(),
    )?
    .unwrap();
    let controller = Controller::new(
        id,
        rift_core::state::ControllerConfig {
            model_id: model,
            objective_sense: rift_core::bounds::ObjectiveSense::Minimize,
            relative_gap_limit: config.gap_limit,
            time_limit_ms: 480_000,
        },
    )?;
    let (sink, _inbox) = EventSink::channel(clock, 64);
    let (_tx, view) = watch::channel(controller.snapshot().clone());
    let mut socket = ReportSocket::bind()?;
    socket.broker = Some(broker.clone());
    let exe = std::env::current_exe()?
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("rift");
    let mut cmd = tokio::process::Command::new(python);
    cmd.current_dir(&paths.workspace)
        .env("RIFT_REPORT_SOCKET", socket.path())
        .env("RIFT_MODEL_ID", model.to_string())
        .env("RIFT_CP_BROKER", &exe)
        .env("RIFT_TEST_PROOF_SRC", repo.join("proof"))
        .env("RIFT_HIGHS_BROKER", &exe)
        .env("RIFT_MPS", paths.model())
        .args([
            "-I",
            "-B",
            "-c",
            "import site,sys;site.addsitedir(sys.argv[1]);exec(open(sys.argv[2]).read())",
        ])
        .arg(tools)
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/broker")
                .join(if snowy { "probe_snowy.py" } else { "probe.py" }),
        );
    let handle = tokio::spawn(socket.serve(
        model,
        Arc::new(ArtifactStore::new(&paths.artifacts)?),
        sink,
        view,
        cancel.clone(),
    ));
    let status = cmd.status().await?;
    cancel.cancel();
    broker.shutdown().await;
    handle.await?;
    anyhow::ensure!(status.success(), "hook probe failed");
    if snowy {
        let solution = rift_core::miplib::SolutionChecker::new(&paths.model())?
            .check(&paths.workspace.join("1471.sol"), || false)?;
        assert_eq!(solution.quality.objective.get(), 1471.);
    } else {
        // The standalone CLI must be able to replay with no live broker or private cache.
        let output = tokio::process::Command::new(&exe)
            .current_dir(&paths.workspace)
            .args([
                "proof",
                "verify",
                "bundle.json",
                "--kind",
                "bound",
                "--value",
                "4",
                "--model",
            ])
            .arg(paths.model())
            .output()
            .await?;
        anyhow::ensure!(
            output.status.success(),
            "offline replay: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let receipt: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(receipt["path"], "solver");
        assert_eq!(receipt["facts"].as_array().unwrap().len(), 2);
        assert!(
            receipt["facts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["cache_hit"] == false)
        );
    }
    // Verify in a different host process, without a working solver interpreter.
    let mut check = tokio::process::Command::new("python3");
    broker.configure_replay(&mut check);
    let ok = check
        .current_dir(&paths.workspace)
        .env("RIFT_SOLVER_PYTHON", "/must-not-recompute")
        .env("RIFT_MPS", paths.model())
        .args(["-I", "-B", "-S"])
        .arg(repo.join("proof/tests/reuse.py"))
        .arg(if snowy { "7" } else { "2" })
        .status()
        .await?;
    anyhow::ensure!(ok.success(), "fact replay failed");
    Ok(())
}

#[tokio::test]
#[ignore = "requires debug rift, pinned solver venv and Lean environment"]
async fn solver_hooks_and_replay() -> Result<()> {
    probe(false).await
}

#[tokio::test]
#[ignore = "requires RIFT_TEST_SNOWY_MPS, debug rift, pinned solver venv and Lean environment"]
async fn snowy_broker_reuse() -> Result<()> {
    probe(true).await
}

#[tokio::test]
async fn broker_rejects_disabled_backend_and_cancels_active_and_queued_workers() -> Result<()> {
    use rift_core::{ArtifactId, protocol::BrokerCommand as Op};
    use rustix::process::{Pid, test_kill_process};
    use std::os::unix::fs::PermissionsExt;
    use tokio::{io::AsyncWriteExt, net::UnixStream, time};

    let temp = tempfile::tempdir()?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id, false)?;
    let args = crate::cli::Cli::try_parse_from([
        "rift",
        "test.mps",
        "--threads",
        "1",
        "--agent-backends",
        "highs",
    ])?;
    let config = crate::config::Settings::default().resolve(args.solve)?;
    let cancel = CancellationToken::new();
    let Some(broker) = Broker::new(
        &paths,
        &config,
        Resources::prepare(id, 1),
        Clock::start(Duration::from_secs(60)),
        cancel.clone(),
    )?
    else {
        assert_ne!(crate::broker::mode(), "solver");
        return Ok(());
    };
    // Hold the single search slot without needing solver wheels in CI.
    let venv = paths.root.join("tools/.venv");
    fs::create_dir_all(venv.join("lib/python3/site-packages"))?;
    fs::create_dir(venv.join("bin"))?;
    let python = venv.join("bin/python");
    fs::write(&python, "#!/bin/sh\necho $$ > pid\nexec sleep 30\n")?;
    fs::set_permissions(&python, fs::Permissions::from_mode(0o700))?;

    async fn submit(broker: &Broker, data: &[u8]) -> Result<serde_json::Value> {
        let (mut tx, mut rx) = UnixStream::pair()?;
        tx.write_all(data).await?;
        broker
            .handle(
                Op::Submit {
                    bytes: data.len() as u64,
                    digest: ArtifactId::of(data),
                },
                &mut rx,
            )
            .await
    }

    assert!(
        submit(&broker, br#"{"backend":"cp-sat"}"#)
            .await
            .unwrap_err()
            .to_string()
            .contains("backend not allowed")
    );
    let request = br#"{"backend":"highs"}"#;
    let first = submit(&broker, request).await?;
    let tasks = paths.root.join("broker/tasks");
    let dir = |v: &serde_json::Value| tasks.join(v["task_id"].as_str().unwrap());
    let pid = time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(id) = fs::read_to_string(dir(&first).join("pid"))
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .and_then(Pid::from_raw)
            {
                break id;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let duplicate = submit(&broker, request).await?;
    assert_eq!(duplicate["task_id"], first["task_id"]);
    assert_eq!(duplicate["cache_hit"], true);
    let queued = submit(
        &broker,
        br#"{"backend":"highs","search":{"random_seed":2}}"#,
    )
    .await?;
    cancel.cancel();
    time::timeout(Duration::from_secs(5), broker.shutdown()).await?;
    assert_eq!(test_kill_process(pid), Err(rustix::io::Errno::SRCH));
    assert!(!dir(&queued).join("pid").exists());
    assert!(submit(&broker, request).await.is_err());
    Ok(())
}
