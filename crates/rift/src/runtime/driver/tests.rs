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
