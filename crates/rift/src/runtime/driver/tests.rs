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
    let address = listener.path().to_owned();
    let finished = listener.finished.clone();
    let mut socket = UnixStream::connect(&address).await?;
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
    // Send a partial method, a disconnected finish, then retry the same
    // finish on a new connection. The delayed body must not be admitted.
    let request = |name: &str, operation| ReportRequest {
        protocol_version: PROTOCOL_VERSION,
        request_id: name.into(),
        model_id: model.id,
        operation,
    };
    let mut late = UnixStream::connect(&address).await?;
    framing::write(
        &mut late,
        &request("late", ReportOperation::Method { evidence_bytes: 4 }),
    )
    .await?;
    let done = request("finish", ReportOperation::Finish);
    let mut first = UnixStream::connect(&address).await?;
    framing::write(&mut first, &done).await?;
    drop(first);
    let finish = tokio::time::timeout(Duration::from_secs(2), inbox.recv())
        .await?
        .context("finish was lost")?;
    assert!(matches!(finish.event, Event::AdaptiveFinished { .. }));
    let mut retry = UnixStream::connect(&address).await?;
    framing::write(&mut retry, &done).await?;
    late.write_all(b"late").await?;
    run.arrived(finish).await?;
    let ack = framing::read::<ReportResponse>(&mut retry)
        .await?
        .context("missing duplicate ACK")?;
    assert!(ack.accepted);
    tokio::time::timeout(Duration::from_secs(2), finished.cancelled()).await?;
    let rejected = framing::read::<ReportResponse>(&mut late)
        .await?
        .context("missing late reply")?;
    assert!(!rejected.accepted);
    assert!(inbox.try_recv().is_err());
    cancel.cancel();
    ipc_task.await?;
    run.journal.finish().await?;
    Ok(())
}
