mod claims;
mod decision;
mod proof;
pub use proof::{Candidate, ProofWindow};

use self::decision::{Conflict, LaneMath};
use crate::{
    ArtifactId, ClaimId, EventId, SessionId,
    bounds::Finite,
    claim::{ClaimDisposition, ClaimRecord},
    event::{AgentKind, Event, EventEnvelope, Lane},
    miplib::VerificationError,
    result::SolveResult,
    state::{
        ControllerConfig, EffectiveBounds, LaneState, LaneStatus, SessionPhase, SolveSnapshot,
        Termination, TerminationReason,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
    ProofGoalIssued {
        goal: crate::proof::ProofGoal,
    },
    ProofGoalInvalidated {
        goal: u64,
        witness: ClaimId,
    },
    ClaimRefuted {
        claim_id: ClaimId,
        witness: ClaimId,
    },
    BoundSubmitted {
        claim_id: ClaimId,
        lane: Lane,
        value: String,
        bits: u64,
    },
    VerifySolution {
        claim_id: ClaimId,
        solution: ArtifactId,
    },
    ClaimChanged {
        claim_id: ClaimId,
        disposition: ClaimDisposition,
        verification_error: Option<VerificationError>,
    },
    NotifyAdaptive {
        feedback: AdaptiveFeedback,
    },
    CorrectedDual {
        claim_id: ClaimId,
        reported: Finite,
        effective: Finite,
    },
    BeginFinalization {
        termination: Termination,
    },
    PublishSnapshot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdaptiveFeedback {
    pub kind: FeedbackKind,
    pub detail: String,
    pub related_claims: Vec<ClaimId>,
    pub revoked_claims: Vec<ClaimId>,
    pub current_primal: Option<Finite>,
    pub current_dual: Option<Finite>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackKind {
    BoundConflict,
    InfeasibilityConflict,
    UnboundednessConflict,
    RejectedClaim,
}

#[derive(Debug, Error)]
pub enum ControllerError {
    #[error("invalid controller time limit or relative gap")]
    InvalidConfig,
    #[error("event {id:?} is out of sequence or belongs to a different session")]
    OutOfSequence { id: EventId },
    #[error("invalid event in {phase:?} phase: {detail}")]
    Phase {
        phase: SessionPhase,
        detail: &'static str,
    },
    #[error("verification does not match the submitted artifact for claim {0:?}")]
    ArtifactMismatch(ClaimId),
}

/// Owns every authoritative state change. Runtime I/O is represented by effects.
pub struct Controller {
    proof: proof::Gate,
    config: ControllerConfig,
    snapshot: SolveSnapshot,
    ledger: BTreeMap<ClaimId, ClaimRecord>,
    baseline: LaneMath,
    adaptive: LaneMath,
    pending: BTreeMap<ClaimId, ArtifactId>,
    awaiting_solution: BTreeMap<ClaimId, Vec<ClaimId>>,
    stop: Option<Termination>,
    baseline_conflict: Option<Conflict>,
}

impl Controller {
    pub fn new(session_id: SessionId, config: ControllerConfig) -> Result<Self, ControllerError> {
        if config.relative_gap_limit.get() < 0.0 || config.time_limit_ms == 0 {
            return Err(ControllerError::InvalidConfig);
        }
        let snapshot = SolveSnapshot {
            proof_window: None,
            proof: Default::default(),
            exact: Default::default(),
            adaptive_cutoff: None,
            proof_token_usage: Default::default(),
            session_id,
            model_id: config.model_id,
            objective_sense: config.objective_sense,
            phase: SessionPhase::Preparing,
            baseline: LaneState::default(),
            adaptive: LaneState::default(),
            effective: EffectiveBounds::default(),
            adaptive_token_usage: Default::default(),
            observer_token_usage: Default::default(),
            adaptive_model: None,
            observer_model: None,
            statistics: Default::default(),
            elapsed_ms: 0,
            remaining_ms: config.time_limit_ms,
            last_event: EventId(0),
            pending_verifications: 0,
            provisional: None,
            termination: None,
        };
        Ok(Self {
            proof: proof::Gate::new(config.relative_gap_limit),
            config,
            snapshot,
            ledger: BTreeMap::new(),
            baseline: LaneMath::default(),
            adaptive: LaneMath::default(),
            pending: BTreeMap::new(),
            awaiting_solution: BTreeMap::new(),
            stop: None,
            baseline_conflict: None,
        })
    }

    pub fn snapshot(&self) -> &SolveSnapshot {
        &self.snapshot
    }

    pub fn claim(&self, id: ClaimId) -> Option<&ClaimRecord> {
        self.ledger.get(&id)
    }

    pub fn claims(&self) -> impl Iterator<Item = &ClaimRecord> {
        self.ledger.values()
    }

    pub fn result(&self) -> Option<SolveResult> {
        SolveResult::from_snapshot(&self.snapshot)
    }

    pub fn envelope(&self, event: Event, elapsed_ms: u64) -> EventEnvelope {
        EventEnvelope {
            session_id: self.snapshot.session_id,
            id: EventId(self.snapshot.last_event.0 + 1),
            elapsed_ms: elapsed_ms.max(self.snapshot.elapsed_ms),
            event,
        }
    }

    pub fn can_commit(&self) -> bool {
        self.snapshot.phase == SessionPhase::Running
            && self.snapshot.provisional.is_some()
            && self.pending.is_empty()
    }

    pub fn apply(&mut self, envelope: EventEnvelope) -> Result<Vec<Effect>, ControllerError> {
        self.check_event(&envelope)?;
        let mut effects = Vec::new();
        let elapsed_ms = envelope.elapsed_ms;
        self.snapshot.last_event = envelope.id;
        self.snapshot.elapsed_ms = elapsed_ms;
        self.snapshot.remaining_ms = self.config.time_limit_ms.saturating_sub(elapsed_ms);
        if self.snapshot.phase == SessionPhase::Running
            && self.stop.is_none()
            && elapsed_ms >= self.config.time_limit_ms
        {
            self.stop(
                TerminationReason::TimeLimit,
                self.config.time_limit_ms,
                None,
                &mut effects,
            );
        }

        match envelope.event {
            Event::SessionStarted => self.snapshot.phase = SessionPhase::Running,
            Event::ProofStarted { independent } => {
                self.proof.live = true;
                self.proof.independent = independent;
            }
            Event::ProofExited { .. } => self.proof.live = false,
            Event::ProofOffered {
                attempt_id,
                snapshot,
                requested,
            } => self.offer_proof(attempt_id, snapshot, requested),
            Event::ProofSubmitted { attempt } => self.submit_proof(attempt),
            Event::ProofChecked {
                attempt, receipt, ..
            } => self.check_proof(attempt, receipt.map(|r| *r)),
            Event::AdaptiveFinished { .. } => {
                self.snapshot.adaptive_cutoff.get_or_insert(envelope.id);
            }
            Event::MethodReceived { .. } => {}
            Event::RefutationSubmitted { claim_id, solution } => {
                let id = ClaimId(envelope.id.0);
                self.proof.witnesses.insert(id, claim_id);
                self.receive_claim(
                    id,
                    Lane::Adaptive,
                    crate::claim::Claim::PrimalSolution { solution },
                    &mut effects,
                );
            }
            Event::BoundReported { value, evidence } => {
                let id = ClaimId(envelope.id.0);
                let q = crate::exact::decimal(&value).ok_or(ControllerError::InvalidConfig)?;
                let finite = crate::exact::display(&q).ok_or(ControllerError::InvalidConfig)?;
                self.proof
                    .numbers
                    .insert(id, crate::exact::normalize(self.config.objective_sense, q));
                self.receive_claim(
                    id,
                    Lane::Adaptive,
                    crate::claim::Claim::DualBound {
                        value: finite,
                        evidence: Some(evidence),
                    },
                    &mut effects,
                );
            }
            Event::LaneStarted { lane } => {
                if self.snapshot.phase == SessionPhase::Running && self.stop.is_none() {
                    let state = self.lane_state_mut(lane);
                    if state.status == LaneStatus::Starting {
                        state.status = LaneStatus::Running;
                    }
                }
            }
            Event::ClaimReceived { lane, claim } => {
                self.receive_claim(ClaimId(envelope.id.0), lane, claim, &mut effects);
            }
            Event::SolutionVerified {
                claim_id,
                submitted_artifact: _,
                result,
            } => self.receive_verification(claim_id, result, &mut effects),
            Event::LaneExited { lane, exit } => {
                let state = self.lane_state_mut(lane);
                if !state.status.has_exited() {
                    state.status = exit.kind.into();
                    state.exit = Some(exit);
                }
            }
            Event::BaselineStatusReported { native_status } => {
                self.snapshot.baseline.native_status = Some(native_status);
            }
            Event::TokenUsageUpdated { agent, usage } => {
                let (previous, count) = match agent {
                    AgentKind::Proof => (
                        &mut self.snapshot.proof_token_usage,
                        &mut self.snapshot.statistics.proof_tokens,
                    ),
                    AgentKind::Adaptive => (
                        &mut self.snapshot.adaptive_token_usage,
                        &mut self.snapshot.statistics.adaptive_tokens,
                    ),
                    AgentKind::Observer => (
                        &mut self.snapshot.observer_token_usage,
                        &mut self.snapshot.statistics.observer_tokens,
                    ),
                };
                if usage.total() >= previous.total() {
                    *previous = usage;
                    *count = usage.total();
                }
            }
            Event::AdaptiveModelSelected { model } => {
                self.snapshot.adaptive_model = Some(model);
            }
            Event::ObserverModelSelected { model } => {
                self.snapshot.observer_model = Some(model);
            }
            Event::ObserverStarted | Event::ObserverReport { .. } => {}
            Event::DeadlineReached => {}
            Event::CancellationRequested => {
                self.stop(TerminationReason::Cancelled, elapsed_ms, None, &mut effects)
            }
            Event::RuntimeFailed { detail } => self.stop(
                TerminationReason::Error,
                elapsed_ms,
                Some(detail),
                &mut effects,
            ),
            Event::CommitDecision => {
                self.reconsider(&mut effects);
                if self.can_commit() {
                    let mut termination = self.snapshot.provisional.take().expect("can commit");
                    if matches!(
                        termination.reason,
                        TerminationReason::Optimal
                            | TerminationReason::GapLimit
                            | TerminationReason::Infeasible
                            | TerminationReason::Unbounded
                            | TerminationReason::Exhausted
                            | TerminationReason::Inconsistent
                    ) {
                        termination.elapsed_ms = elapsed_ms.min(self.config.time_limit_ms);
                    }
                    self.freeze_result(&termination);
                    self.snapshot.phase = SessionPhase::Finalizing;
                    self.snapshot.termination = Some(termination.clone());
                    effects.push(Effect::BeginFinalization { termination });
                }
            }
            Event::FinalizationCompleted => self.snapshot.phase = SessionPhase::Finished,
        }
        if self.snapshot.phase == SessionPhase::Running {
            self.reconsider(&mut effects);
        }
        self.snapshot.pending_verifications = self.pending.len();
        for effect in &mut effects {
            if let Effect::NotifyAdaptive { feedback } = effect {
                feedback.current_primal = self.snapshot.effective.primal.map(|p| p.bound.value);
                feedback.current_dual = self.snapshot.effective.dual.map(|d| d.value);
            }
        }
        effects.push(Effect::PublishSnapshot);
        Ok(effects)
    }

    fn check_event(&self, envelope: &EventEnvelope) -> Result<(), ControllerError> {
        if envelope.id.0 != self.snapshot.last_event.0 + 1
            || envelope.session_id != self.snapshot.session_id
            || envelope.elapsed_ms < self.snapshot.elapsed_ms
        {
            return Err(ControllerError::OutOfSequence { id: envelope.id });
        }
        let phase = self.snapshot.phase;
        let phase_error = |detail| ControllerError::Phase { phase, detail };
        match &envelope.event {
            Event::SessionStarted if phase == SessionPhase::Preparing => {}
            _ if phase == SessionPhase::Finished => return Err(phase_error("already finished")),
            _ if phase == SessionPhase::Preparing => {
                return Err(phase_error("start session first"));
            }
            Event::SessionStarted => return Err(phase_error("session already started")),
            Event::FinalizationCompleted if phase != SessionPhase::Finalizing => {
                return Err(phase_error("finalization has not begun"));
            }
            Event::CommitDecision if phase != SessionPhase::Running => {
                return Err(phase_error("decision requires an active session"));
            }
            Event::DeadlineReached if envelope.elapsed_ms < self.config.time_limit_ms => {
                return Err(phase_error("deadline has not elapsed"));
            }
            Event::SolutionVerified {
                claim_id,
                submitted_artifact,
                ..
            } if self
                .pending
                .get(claim_id)
                .is_some_and(|id| id != submitted_artifact) =>
            {
                return Err(ControllerError::ArtifactMismatch(*claim_id));
            }
            _ => {}
        }
        Ok(())
    }

    fn lane_state_mut(&mut self, lane: Lane) -> &mut LaneState {
        match lane {
            Lane::Baseline => &mut self.snapshot.baseline,
            Lane::Adaptive => &mut self.snapshot.adaptive,
        }
    }

    fn feedback(
        &self,
        kind: FeedbackKind,
        detail: String,
        related_claims: Vec<ClaimId>,
        revoked_claims: Vec<ClaimId>,
    ) -> Effect {
        Effect::NotifyAdaptive {
            feedback: AdaptiveFeedback {
                kind,
                detail,
                related_claims,
                revoked_claims,
                current_primal: None,
                current_dual: None,
            },
        }
    }
}
