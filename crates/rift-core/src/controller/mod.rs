mod claims;
mod decision;
mod proof;
mod recovery;

use self::decision::{Conflict, LaneMath};
use crate::{
    ArtifactId, ClaimId, EventId, SessionId,
    bounds::Finite,
    claim::{ClaimDisposition, ClaimRecord, TrustLevel},
    event::{AgentKind, BindingStatus, Event, EventEnvelope, Lane},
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
    ResumeAdaptive {
        block: u64,
        reason: crate::state::ResumeReason,
    },
    ProofGoalChanged {
        goal: Option<crate::proof::ProofGoal>,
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
    ProofGoal,
    GoalWithdrawn,
    ProofRejected,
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
    config: ControllerConfig,
    snapshot: SolveSnapshot,
    ledger: BTreeMap<ClaimId, ClaimRecord>,
    baseline: LaneMath,
    adaptive: LaneMath,
    pending: BTreeMap<ClaimId, ArtifactId>,
    awaiting_solution: BTreeMap<ClaimId, Vec<ClaimId>>,
    stop: Option<Termination>,
    baseline_conflict: Option<Conflict>,
    recovery: Option<recovery::Blocked>,
}

impl Controller {
    pub fn new(session_id: SessionId, config: ControllerConfig) -> Result<Self, ControllerError> {
        if config.relative_gap_limit.get() < 0.0 || config.time_limit_ms == 0 {
            return Err(ControllerError::InvalidConfig);
        }
        let snapshot = SolveSnapshot {
            session_id,
            model_id: config.model_id,
            objective_sense: config.objective_sense,
            no_verify: config.no_verify,
            phase: SessionPhase::Preparing,
            baseline: if config.no_baseline {
                LaneState {
                    status: LaneStatus::Disabled,
                    ..Default::default()
                }
            } else {
                LaneState::default()
            },
            adaptive: LaneState::default(),
            effective: EffectiveBounds::default(),
            proof: Default::default(),
            proof_finished_ms: None,
            binding: None,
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
            config,
            snapshot,
            ledger: BTreeMap::new(),
            baseline: LaneMath::default(),
            adaptive: LaneMath::default(),
            pending: BTreeMap::new(),
            awaiting_solution: BTreeMap::new(),
            stop: None,
            baseline_conflict: None,
            recovery: None,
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

    /// Drain pending checks and queued conflicts before committing an Adaptive decision.
    pub fn can_review(&self) -> bool {
        self.snapshot.phase == SessionPhase::Running
            && self.snapshot.provisional.as_ref().is_some_and(|decision| {
                self.stop.is_some()
                    || (self.config.no_verify && decision.trust == Some(TrustLevel::AgentReported))
                    || self.snapshot.proof.status == crate::proof::ProofStatus::Verified
                    || matches!(
                        decision.reason,
                        TerminationReason::Inconsistent
                            | TerminationReason::Exhausted
                            | TerminationReason::ResourceLimit
                    )
            })
    }

    pub fn can_commit(&self) -> bool {
        self.can_review() && self.pending.is_empty()
    }

    fn begin_finalization(&mut self, termination: Termination, effects: &mut Vec<Effect>) {
        if let Some(binding) = &mut self.snapshot.binding
            && binding.status == BindingStatus::Checking
        {
            binding.status = BindingStatus::Interrupted;
            binding.detail = "solve ended before binding finished".into();
        }
        if self.snapshot.proof.goal.is_some() && self.snapshot.proof_finished_ms.is_none() {
            self.snapshot.proof.status = crate::proof::ProofStatus::Interrupted;
        }
        self.snapshot.phase = SessionPhase::Finalizing;
        self.snapshot.termination = Some(termination.clone());
        effects.push(Effect::BeginFinalization { termination });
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
            Event::ReplayPreloaded { preload_ms } => {
                if self.accepts_proof_event() {
                    self.snapshot.proof.preload_ms = Some(preload_ms);
                }
            }
            Event::ProofGoalPublished { goal_id, source_ms } => {
                if self.accepts_proof_event() {
                    self.goal_published(goal_id, source_ms, &mut effects);
                }
            }
            Event::ProofGoalReady { goal_id, goal_ms } => {
                if self.accepts_proof_event() {
                    let proof = &mut self.snapshot.proof;
                    if proof.id() == Some(goal_id)
                        && proof.status == crate::proof::ProofStatus::Preparing
                        && proof.source_ms.is_some()
                    {
                        proof.goal_ms = Some(goal_ms);
                        proof.status = crate::proof::ProofStatus::AwaitingProof;
                        // Codex may have blocked after the source was published.
                        self.progress(crate::state::ResumeReason::ProofGoal);
                    }
                }
            }
            Event::ProofGoalFailed { goal_id, error } => {
                if self.accepts_proof_event()
                    && self.snapshot.proof.id() == Some(goal_id)
                    && self.snapshot.proof.status == crate::proof::ProofStatus::Preparing
                {
                    self.reject_proof(error, &mut effects);
                }
            }
            Event::ProofSubmitted {
                goal_id,
                binding_revision,
                snapshot,
            } => {
                if self.accepts_proof_event() {
                    self.submit_proof(goal_id, binding_revision, snapshot);
                }
            }
            Event::ReplayCompleted {
                goal_id,
                attempt,
                snapshot,
                outcome,
            } => {
                if self.accepts_proof_event() {
                    self.replay_completed(goal_id, attempt, snapshot, outcome, &mut effects);
                }
            }
            Event::BindingUpdated { binding } => {
                if !self.config.no_verify
                    && self.snapshot.phase == SessionPhase::Running
                    && self.snapshot.binding.as_ref().is_none_or(|old| {
                        binding.revision > old.revision
                            || (binding.revision == old.revision
                                && old.snapshot == binding.snapshot
                                && old.module == binding.module
                                && old.declaration == binding.declaration
                                && old.status == BindingStatus::Checking)
                    })
                {
                    if matches!(
                        binding.status,
                        BindingStatus::Passed | BindingStatus::Failed
                    ) {
                        self.progress(crate::state::ResumeReason::BindingFinished);
                    }
                    self.snapshot.binding = Some(binding);
                    // A new revision supersedes the old binding immediately, even
                    // between a successful Replay and the final decision.
                    if matches!(
                        self.snapshot.proof.status,
                        crate::proof::ProofStatus::Replaying | crate::proof::ProofStatus::Verified
                    ) {
                        self.reject_proof(
                            "binding_changed: wait for the new binding to pass, then resubmit the matching proof".into(),
                            &mut effects,
                        );
                    }
                }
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
                if state.exit.is_none() {
                    state.status = exit.kind.into();
                    state.exit = Some(exit);
                }
            }
            Event::BaselineStatusReported { native_status } => {
                self.snapshot.baseline.native_status = Some(native_status);
            }
            Event::TokenUsageUpdated { agent, usage } => {
                let (previous, count) = match agent {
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
            event @ (Event::AdaptiveBlocked { .. }
            | Event::AdaptiveIdle { .. }
            | Event::AdaptiveResumed { .. }
            | Event::AdaptiveResumeFailed { .. }) => self.track_recovery(event),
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
                            | TerminationReason::Infeasible
                            | TerminationReason::Unbounded
                            | TerminationReason::Exhausted
                            | TerminationReason::Inconsistent
                    ) {
                        termination.elapsed_ms = elapsed_ms.min(self.config.time_limit_ms);
                    }
                    if termination.trust == Some(TrustLevel::AgentReported)
                        && self.snapshot.proof.status == crate::proof::ProofStatus::Verified
                    {
                        self.accept_proof(&mut termination);
                    }
                    self.begin_finalization(termination, &mut effects);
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
            Event::LaneStarted {
                lane: Lane::Baseline,
            }
            | Event::LaneExited {
                lane: Lane::Baseline,
                ..
            }
            | Event::ClaimReceived {
                lane: Lane::Baseline,
                ..
            }
            | Event::BaselineStatusReported { .. }
                if self.config.no_baseline =>
            {
                return Err(phase_error("baseline is disabled"));
            }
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
