use super::EventSink;
use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    session::PreparedModel,
};
use rift_core::{
    ArtifactId, ClaimId, ModelId,
    event::Event,
    miplib::{SolutionChecker, VerificationError, VerificationResult, VerifiedSolution},
};
use std::sync::Arc;
use tokio::{sync::Semaphore, task::JoinSet};
use tokio_util::sync::CancellationToken;

pub(super) struct Verifier {
    pub(super) proof: Option<Arc<crate::proof::session::Session>>,
    pub(super) broker: Option<Arc<crate::broker::Broker>>,
    model: Arc<PreparedModel>,
    artifacts: Arc<ArtifactStore>,
    pub(super) cancel: CancellationToken,
    concurrency: Arc<Semaphore>,
    proof_worker: Arc<Semaphore>,
    pub(super) tasks: JoinSet<()>,
}

impl Verifier {
    pub(super) fn new(
        model: Arc<PreparedModel>,
        artifacts: Arc<ArtifactStore>,
        cancel: CancellationToken,
        concurrency: usize,
    ) -> Self {
        Self {
            proof: None,
            broker: None,
            model,
            artifacts,
            cancel,
            concurrency: Arc::new(Semaphore::new(concurrency)),
            // Large theorem exports can consume substantial memory. Keep primal
            // checks independent so Baseline can still finish during a replay.
            proof_worker: Arc::new(Semaphore::new(1)),
            tasks: JoinSet::new(),
        }
    }

    pub(super) fn start_proof(&mut self, goal: rift_core::controller::ProofGoal, sink: EventSink) {
        let model = Arc::clone(&self.model);
        let broker = self.broker.clone();
        let session = self.proof.clone();
        let proof = self.artifacts.path(ArtifactKind::Evidence, goal.evidence);
        let cancel = self.cancel.clone();
        let gate = Arc::clone(&self.proof_worker);
        self.tasks.spawn(async move {
            let _permit = tokio::select! {
                permit = gate.acquire_owned() => permit.expect("verification semaphore is open"),
                _ = cancel.cancelled() => return,
            };
            let result = tokio::select! {
                res = crate::proof::verify(&goal, &model, &proof, sink.clock.remaining(), broker.as_deref(),session.as_deref()) =>
                    res.map_err(|e| format!("Lean verification failed: {e:#}")),
                _ = cancel.cancelled() => return,
            };
            let _ = sink.event(Event::ProofVerified { goal, result }).await;
        });
    }

    pub(super) fn start(&mut self, claim_id: ClaimId, artifact: ArtifactId, sink: EventSink) {
        let model = Arc::clone(&self.model);
        let artifacts = Arc::clone(&self.artifacts);
        let cancel = self.cancel.clone();
        let gate = Arc::clone(&self.concurrency);
        self.tasks.spawn(async move {
            let permit = tokio::select! {
                permit = gate.acquire_owned() => permit.expect("verification semaphore is open"),
                _ = cancel.cancelled() => return,
            };
            let clock = sink.clock;
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let interrupted = || cancel.is_cancelled() || clock.expired();
                verify_artifact(&model.checker, model.id, &artifacts, artifact, interrupted)
            })
            .await;
            let result = match result {
                Ok(Ok(result)) => result,
                Ok(Err(error)) => VerificationResult::Rejected { error },
                Err(error) => VerificationResult::Rejected {
                    error: VerificationError::Decode {
                        message: format!("verification worker: {error}"),
                    },
                },
            };
            let _ = sink
                .event(Event::SolutionVerified {
                    claim_id,
                    submitted_artifact: artifact,
                    result,
                })
                .await;
        });
    }
}

fn verify_artifact(
    checker: &SolutionChecker,
    model_id: ModelId,
    artifacts: &ArtifactStore,
    artifact: ArtifactId,
    mut interrupted: impl FnMut() -> bool,
) -> Result<VerificationResult, VerificationError> {
    let checked = checker.check(
        &artifacts.path(ArtifactKind::Solution, artifact),
        &mut interrupted,
    )?;
    let artifact_id = artifacts
        .store_checked(&checked, &mut interrupted)
        .map_err(|error| {
            if interrupted() {
                VerificationError::Interrupted
            } else {
                VerificationError::Checker {
                    message: format!("store verified solution: {error}"),
                }
            }
        })?;
    Ok(VerificationResult::Accepted {
        exact_objective: Some(checked.exact_objective),
        strict: checked.strict,
        solution: VerifiedSolution {
            model_id,
            artifact_id,
            quality: checked.quality,
        },
    })
}
