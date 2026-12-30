use super::{Clock, EventSink, Running, SolutionChecks};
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
        summary: serde_json::Value::Null,
        sense: ObjectiveSense::Minimize,
        checker: SolutionChecker::new(&model_path)?,
    });
    let id = SessionId(uuid::Uuid::new_v4());
    let controller = Controller::new(
        id,
        ControllerConfig {
            no_baseline: false,
            no_verify: false,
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
    let (listener, _bindings) = ReportSocket::bind()?;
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
        SolutionChecks::new(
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
async fn finalization_wakes_a_waiting_baseline_claim_without_admitting_it() -> Result<()> {
    let (sink, mut inbox) = EventSink::channel(Clock::start(Duration::from_secs(5)), 1);
    sink.admission.send_replace(super::Admission::Reviewing);
    let pending = sink.submit(Lane::Baseline, Claim::Infeasible);
    tokio::pin!(pending);
    tokio::select! {
        biased;
        result = &mut pending => panic!("claim completed during review: {result:?}"),
        _ = std::future::ready(()) => {}
    }
    sink.close_claims();
    let error = tokio::time::timeout(Duration::from_secs(1), pending)
        .await?
        .unwrap_err();
    assert!(error.is::<crate::runtime::SessionFinalizing>());
    assert!(inbox.is_empty());

    // Closing admission must leave the lane exit channel usable.
    let event = Event::LaneExited {
        lane: Lane::Baseline,
        exit: rift_core::event::LaneExit {
            kind: rift_core::event::LaneExitKind::Cancelled,
            native_status: None,
            detail: None,
        },
    };
    sink.event(event.clone()).await?;
    assert_eq!(inbox.try_recv()?.event, event);
    Ok(())
}
