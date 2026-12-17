use super::{Clock, EventSink, Running, Verifier};
use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    cli::Format,
    framing,
    ipc::ReportSocket,
    journal::Journal,
    session::PreparedModel,
};
use anyhow::{Context, Result};
use rift_core::{
    ArtifactId, ModelId, SessionId,
    bounds::{Finite, ObjectiveSense},
    claim::{Claim, TrustLevel},
    controller::Controller,
    event::{Event, Lane},
    miplib::SolutionChecker,
    protocol::{PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse},
    state::ControllerConfig,
};
use std::{sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, net::UnixStream, sync::watch};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn adaptive_socket_copies_artifacts_and_acknowledges_verified_claims() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mps = b"ROWS\n N OBJ\nCOLUMNS\n x OBJ 3\nENDATA\n";
    let model_path = temp.path().join("model.mps");
    std::fs::write(&model_path, mps)?;
    let model = Arc::new(PreparedModel {
        id: ModelId::of(mps),
        name: "check".into(),
        sense: ObjectiveSense::Minimize,
        checker: SolutionChecker::new(&model_path)?,
    });
    let id = SessionId(uuid::Uuid::new_v4());
    let controller = Controller::new(
        id,
        ControllerConfig {
            model_id: model.id,
            objective_sense: model.sense,
            relative_gap_limit: Finite::ZERO,
            time_limit_ms: 5_000,
        },
    )?;
    let (snapshots, view) = watch::channel(controller.snapshot().clone());
    let (feedback, _) = watch::channel(None);
    let (sink, mut inbox) = EventSink::channel(Clock::start(Duration::from_secs(5)), 8);
    let cancel = CancellationToken::new();
    let artifacts = Arc::new(ArtifactStore::new(temp.path())?);
    let listener = ReportSocket::bind()?;
    let mut socket = UnixStream::connect(listener.path()).await?;
    let ipc_task = tokio::spawn(listener.serve(
        model.id,
        Arc::clone(&artifacts),
        sink.clone(),
        view,
        cancel.clone(),
    ));
    let mut run = Running::new(
        controller,
        Journal::start(temp.path().join("test.jsonl"), Format::Json)?,
        sink,
        snapshots,
        feedback,
        None,
        Verifier::new(
            Arc::clone(&model),
            Arc::clone(&artifacts),
            cancel.clone(),
            1,
        ),
    );
    run.apply(Event::SessionStarted, 0, None).await?;
    run.apply(
        Event::LaneStarted {
            lane: Lane::Adaptive,
        },
        0,
        None,
    )
    .await?;
    let candidate = b"=obj= 12.000001\nx 4\n";
    let candidate_id = ArtifactId::of(candidate);
    framing::write(
        &mut socket,
        &ReportRequest {
            protocol_version: PROTOCOL_VERSION,
            request_id: "test-solution".into(),
            model_id: model.id,
            operation: ReportOperation::PrimalSolution {
                solution_bytes: candidate.len() as u64,
            },
        },
    )
    .await?;
    socket.write_all(candidate).await?;
    let claim = tokio::time::timeout(Duration::from_secs(2), inbox.recv())
        .await?
        .context("missing claim from IPC")?;
    assert_eq!(
        claim.event,
        Event::ClaimReceived {
            lane: Lane::Adaptive,
            claim: Claim::PrimalSolution {
                solution: candidate_id
            },
        }
    );
    assert_eq!(
        std::fs::read(artifacts.path(ArtifactKind::Solution, candidate_id))?,
        candidate
    );
    run.arrived(claim).await?;
    assert!(run.controller.snapshot().effective.primal.is_none());
    let verified = tokio::time::timeout(Duration::from_secs(2), inbox.recv())
        .await?
        .context("missing original-space verification")?;
    run.arrived(verified).await?;
    let response: ReportResponse = framing::read(&mut socket)
        .await?
        .context("missing IPC reply")?;
    assert_eq!(response.request_id, "test-solution");
    assert_eq!(response.trust, Some(TrustLevel::MiplibVerified));
    assert!(response.accepted);
    let incumbent = run.controller.snapshot().effective.primal.unwrap();
    assert_eq!(incumbent.bound.value.get(), 12.0);
    assert_ne!(incumbent.solution.artifact_id, candidate_id);
    assert_eq!(
        std::fs::read_to_string(
            artifacts.path(ArtifactKind::Solution, incumbent.solution.artifact_id)
        )?,
        "=obj= 1.2e1\nx 4\n",
    );
    cancel.cancel();
    ipc_task.await?;
    run.journal.finish().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires the pinned Lean toolchain, mathlib and proof sandbox"]
async fn controller_closes_after_independent_lean_replay() -> Result<()> {
    use rift_core::{claim::FormalBound, state::TerminationReason};
    let temp = tempfile::tempdir()?;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let input = std::fs::read(root.join("examples/first.mps"))?;
    let path = temp.path().join("model.mps");
    std::fs::write(&path, &input)?;
    let model = Arc::new(PreparedModel {
        id: ModelId::of(&input),
        name: "first".into(),
        sense: ObjectiveSense::Minimize,
        checker: SolutionChecker::new(&path)?,
    });
    let proof = root.join("proof/examples/first");
    let json = serde_json::to_vec(&serde_json::json!({
        "solution": std::fs::read_to_string(proof.join("Solution.lean"))?,
        "native": std::fs::read_to_string(proof.join("Native.lean"))?,
    }))?;
    let artifacts = Arc::new(ArtifactStore::new(temp.path())?);
    let evidence = artifacts
        .receive(
            ArtifactKind::Evidence,
            json.len() as u64,
            &mut json.as_slice(),
        )
        .await?;
    let mut sol = &b"=obj= 4\nX 2\nY 1\n"[..];
    let solution = artifacts
        .receive(ArtifactKind::Solution, sol.len() as u64, &mut sol)
        .await?;
    let controller = Controller::new(
        SessionId(uuid::Uuid::new_v4()),
        ControllerConfig {
            model_id: model.id,
            objective_sense: model.sense,
            relative_gap_limit: Finite::ZERO,
            time_limit_ms: 180_000,
        },
    )?;
    let (snapshots, _) = watch::channel(controller.snapshot().clone());
    let (feedback, _) = watch::channel(None);
    let (sink, mut inbox) = EventSink::channel(Clock::start(Duration::from_secs(180)), 8);
    let cancel = CancellationToken::new();
    let mut run = Running::new(
        controller,
        Journal::start(temp.path().join("journal.jsonl"), Format::Json)?,
        sink.clone(),
        snapshots,
        feedback,
        None,
        Verifier::new(model, artifacts, cancel.clone(), 2),
    );
    let lane = Lane::Adaptive;
    run.apply(Event::SessionStarted, 0, None).await?;
    run.apply(Event::LaneStarted { lane }, 0, None).await?;
    let claim = Claim::DualBound {
        value: 4.0.try_into()?,
        evidence: Some(evidence),
        formal: Some(FormalBound {
            decimal: "4.00000".into(),
            optimal: true,
        }),
    };
    let mut receipt = sink.claim(lane, claim).await?;
    sink.submit(lane, Claim::PrimalSolution { solution })
        .await?;
    run.arrived(inbox.recv().await.unwrap()).await?;
    assert!(run.controller.snapshot().effective.dual.is_none());
    assert!(receipt.try_recv().is_err());
    for _ in 0..3 {
        run.arrived(
            tokio::time::timeout(Duration::from_secs(175), inbox.recv())
                .await?
                .unwrap(),
        )
        .await?;
    }
    let verified = receipt.await?;
    assert_eq!(verified.trust, TrustLevel::Native, "{:?}", verified.detail);
    assert!(run.controller.can_commit());
    run.apply(Event::CommitDecision, sink.clock.elapsed(), None)
        .await?;
    let end = run.controller.snapshot().termination.as_ref().unwrap();
    assert_eq!(end.reason, TerminationReason::Optimal);
    assert_eq!(end.trust, Some(TrustLevel::Native));
    run.journal.finish().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires built debug rift, prepared Lean profile and real proof sandbox"]
async fn online_proof_tasks_and_controller() -> Result<()> {
    use std::{fs, path::Path};
    use tokio::process::Command;
    let temp = tempfile::tempdir()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join("examples/first.mps").canonicalize()?;
    let model = Arc::new(PreparedModel {
        id: ModelId::of(&fs::read(&path)?),
        name: "first".into(),
        sense: ObjectiveSense::Minimize,
        checker: SolutionChecker::new(&path)?,
    });
    let controller = Controller::new(
        SessionId(uuid::Uuid::new_v4()),
        ControllerConfig {
            model_id: model.id,
            objective_sense: model.sense,
            relative_gap_limit: Finite::ZERO,
            time_limit_ms: 600_000,
        },
    )?;
    let (snapshots, view) = watch::channel(controller.snapshot().clone());
    let (feedback, _) = watch::channel(None);
    let clock = Clock::start(Duration::from_secs(600));
    let (sink, mut inbox) = EventSink::channel(clock, 8);
    let cancel = CancellationToken::new();
    let artifacts = Arc::new(ArtifactStore::new(temp.path())?);
    let id = SessionId(uuid::Uuid::new_v4());
    let resources = crate::runtime::resources::Resources::prepare(id, 2);
    let mut listener = ReportSocket::bind()?;
    let mut allowed = Vec::new();
    if let Some(python) = std::env::var_os("RIFT_SOLVER_PYTHON") {
        use clap::Parser;
        let cli =
            crate::cli::Cli::try_parse_from(["rift", path.to_str().unwrap(), "--threads", "2"])?;
        let config = crate::config::Settings::default().resolve(cli.solve)?;
        let paths = crate::session::SessionPaths::create(temp.path(), id, false)?;
        let tools = paths.root.join("tools");
        fs::create_dir(&tools)?;
        std::os::unix::fs::symlink(
            Path::new(&python).ancestors().nth(2).unwrap(),
            tools.join(".venv"),
        )?;
        allowed = crate::broker::allowed(&config);
        listener.broker =
            crate::broker::Broker::new(&paths, &config, resources.clone(), clock, cancel.clone())?;
    }
    let session = crate::proof::session::Session::new(
        temp.path().join("proof"),
        model.clone(),
        2,
        clock,
        cancel.child_token(),
        resources,
        allowed,
    )?;
    let endpoint = listener.path().to_owned();
    session.instance().await?;
    listener.proof = Some(session.clone());
    let mut verifier = Verifier::new(model.clone(), artifacts.clone(), cancel.clone(), 1);
    verifier.proof = Some(session.clone());
    let broker = listener.broker.clone();
    verifier.broker = broker.clone();
    let mut run = Running::new(
        controller,
        Journal::start(temp.path().join("events"), Format::Json)?,
        sink.clone(),
        snapshots,
        feedback,
        None,
        verifier,
    );
    run.apply(Event::SessionStarted, 0, None).await?;
    run.apply(
        Event::LaneStarted {
            lane: Lane::Adaptive,
        },
        0,
        None,
    )
    .await?;
    #[cfg(target_os = "linux")]
    let mailbox = temp.path().join("mailbox");
    #[cfg(target_os = "linux")]
    let relay = tokio::spawn(
        crate::ipc_relay::Relay::create(mailbox.clone(), endpoint.clone())?.serve(cancel.clone()),
    );
    let socket = tokio::spawn(listener.serve(model.id, artifacts, sink, view, cancel.clone()));
    let exe = std::env::current_exe()?
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("rift");
    let worker = async {
        let mut cmd = Command::new("python3");
        cmd.current_dir(temp.path())
            .env("RIFT_MPS", path)
            .env("RIFT_MODEL_ID", model.id.to_string())
            .env("RIFT_PROOF_CLIENT", &exe)
            .env(
                "RIFT_GOAL",
                temp.path().join("proof/targets/current/Goal.lean"),
            )
            .env(
                "RIFT_INSTANCE",
                temp.path().join("proof/targets/instance/Instance.lean"),
            )
            .env("RIFT_REPORT_SOCKET", endpoint)
            .arg("-I")
            .arg(root.join("proof/tests/online.py"));
        if broker.is_some() {
            cmd.env("RIFT_HIGHS_BROKER", &exe);
        }
        if let Some(profile) = crate::proof::profile::load()
            && let Some(lib) = profile.lib
        {
            cmd.env("RIFT_LEAN_LIB", lib)
                .env("RIFT_LEAN_PREFIX", profile.prefix)
                .env("RIFT_MATHLIB", profile.mathlib);
        }
        #[cfg(target_os = "linux")]
        cmd.env("RIFT_REPORT_MAILBOX", mailbox);
        cmd.status().await
    };
    tokio::pin!(worker);
    let result = loop {
        tokio::select! {
            arrival=inbox.recv()=>run.arrived(arrival.context("closed")?).await?,
            status=&mut worker=>break status?,
        }
    };
    cancel.cancel();
    session.shutdown().await;
    if let Some(broker) = &broker {
        broker.shutdown().await;
    }
    socket.await?;
    #[cfg(target_os = "linux")]
    relay.await?;
    anyhow::ensure!(result.success(), "proof command integration failed");
    assert_eq!(
        run.controller
            .snapshot()
            .effective
            .dual
            .unwrap()
            .value
            .get(),
        4.0
    );
    run.journal.finish().await?;
    Ok(())
}
