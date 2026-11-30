use crate::{
    ArtifactId, ClaimId, EventId, SessionId,
    bounds::{Finite, Gap, relative_gap},
    claim::{Claim, ClaimDisposition, ClaimRecord, TrustLevel, TrustPolicy},
    event::{AgentKind, Event, EventEnvelope, Lane},
    result::SolveResult,
    state::{
        AcceptedBound, Conclusion, ConclusionKind, ControllerConfig, EffectiveBounds, Incumbent,
        LaneState, LaneStatus, SessionPhase, SolveSnapshot, Termination, TerminationReason,
    },
    verifier::{VerificationError, VerificationResult, VerifiedSolution},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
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
    pub remaining_ms: u64,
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
    #[error("invalid controller tolerances, time limit or relative gap")]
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
}

impl Controller {
    pub fn new(session_id: SessionId, config: ControllerConfig) -> Result<Self, ControllerError> {
        if !config.tolerances.valid()
            || config.relative_gap_limit.get() < 0.0
            || config.time_limit_ms == 0
        {
            return Err(ControllerError::InvalidConfig);
        }
        let snapshot = SolveSnapshot {
            session_id,
            model_id: config.model_id,
            objective_sense: config.objective_sense,
            trust_policy: config.trust_policy,
            phase: SessionPhase::Preparing,
            baseline: LaneState::default(),
            adaptive: LaneState::default(),
            effective: EffectiveBounds::default(),
            resources: Default::default(),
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
            Event::ResourceSample { usage } => {
                self.snapshot.resources = usage;
                self.snapshot.statistics.peak_memory_bytes = self
                    .snapshot
                    .statistics
                    .peak_memory_bytes
                    .max(usage.memory_bytes);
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
            Event::ObserverModelSelected { model } => {
                self.snapshot.observer_model = Some(model);
            }
            Event::ObserverStarted | Event::ObserverReport { .. } => {}
            Event::DeadlineReached => {}
            Event::CancellationRequested => {
                self.stop(TerminationReason::Cancelled, elapsed_ms, None, &mut effects)
            }
            Event::ResourceLimitReached { detail } => self.stop(
                TerminationReason::ResourceLimit,
                elapsed_ms,
                Some(detail),
                &mut effects,
            ),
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

    fn receive_claim(&mut self, id: ClaimId, lane: Lane, claim: Claim, effects: &mut Vec<Effect>) {
        let lane_running = self.lane_state_mut(lane).status == LaneStatus::Running;
        let trust = match lane {
            Lane::Baseline => TrustLevel::SolverReported,
            Lane::Adaptive => TrustLevel::AgentReported,
        };
        self.ledger.insert(
            id,
            ClaimRecord {
                id,
                source: lane,
                elapsed_ms: self.snapshot.elapsed_ms,
                claim: claim.clone(),
                trust,
                disposition: ClaimDisposition::Pending,
                verified: None,
                detail: None,
            },
        );
        if self.snapshot.phase != SessionPhase::Running || self.stop.is_some() || !lane_running {
            self.reject(
                id,
                "lane is no longer accepting claims".into(),
                None,
                effects,
            );
            return;
        }
        match claim {
            Claim::PrimalSolution { solution } => {
                self.pending.insert(id, solution);
                effects.push(Effect::VerifySolution {
                    claim_id: id,
                    solution,
                });
            }
            Claim::Optimal { solution, .. } => self.resolve_optimal(id, solution, effects),
            Claim::Retract { claim_id } if lane == Lane::Adaptive => {
                self.retract(id, claim_id, effects);
            }
            Claim::Retract { .. } => self.reject(
                id,
                "the baseline channel cannot retract claims".into(),
                None,
                effects,
            ),
            Claim::Unbounded if lane == Lane::Adaptive => self.reject(
                id,
                "only the baseline channel can claim unboundedness".into(),
                None,
                effects,
            ),
            _ => self.accept(id, effects),
        }
    }

    fn receive_verification(
        &mut self,
        id: ClaimId,
        result: VerificationResult,
        effects: &mut Vec<Effect>,
    ) {
        if self.pending.remove(&id).is_none() {
            return;
        }
        match result {
            VerificationResult::Accepted { solution }
                if solution.model_id == self.config.model_id =>
            {
                let record = self.ledger.get_mut(&id).expect("pending claim in ledger");
                record.trust = TrustLevel::Verified;
                record.verified = Some(solution);
                self.accept(id, effects);
            }
            VerificationResult::Accepted { .. } => {
                self.reject(
                    id,
                    "solution was verified against a different model".into(),
                    None,
                    effects,
                );
            }
            VerificationResult::Rejected { error } => {
                self.reject(id, error.to_string(), Some(error), effects);
            }
        }
        self.resolve_dependents(id, effects);
    }

    fn resolve_dependents(&mut self, solution: ClaimId, effects: &mut Vec<Effect>) {
        if let Some(claims) = self.awaiting_solution.remove(&solution) {
            for id in claims {
                if self.ledger[&id].disposition == ClaimDisposition::Pending {
                    self.resolve_optimal(id, solution, effects);
                }
            }
        }
    }

    fn resolve_optimal(&mut self, id: ClaimId, solution: ClaimId, effects: &mut Vec<Effect>) {
        let record = &self.ledger[&id];
        let Claim::Optimal { bound, .. } = record.claim else {
            unreachable!("non-optimal claim in optimal verification");
        };
        let reference = self.ledger.get(&solution).filter(|candidate| {
            matches!(candidate.claim, Claim::PrimalSolution { .. })
                && (record.source == Lane::Adaptive || candidate.source == Lane::Baseline)
        });
        match reference {
            Some(candidate) if candidate.disposition == ClaimDisposition::Pending => {
                self.awaiting_solution.entry(solution).or_default().push(id);
            }
            Some(candidate) if candidate.disposition == ClaimDisposition::Accepted => {
                let objective = candidate
                    .verified
                    .expect("accepted primal verified")
                    .quality
                    .objective;
                let (primal, dual) = (self.normalize(objective), self.normalize(bound));
                if self.above(primal, dual) {
                    self.reject(
                        id,
                        "reported optimal bound does not close the gap to the referenced solution"
                            .into(),
                        None,
                        effects,
                    );
                } else {
                    // An upper/lower crossing is handled with the same precedence
                    // as a standalone dual bound.
                    self.accept(id, effects);
                }
            }
            _ => self.reject(
                id,
                "optimal claim requires an accepted primal solution".into(),
                None,
                effects,
            ),
        }
    }

    fn retract(&mut self, id: ClaimId, target: ClaimId, effects: &mut Vec<Effect>) {
        let owned = self.ledger.get(&target).is_some_and(|record| {
            target != id
                && record.source == Lane::Adaptive
                && !matches!(record.claim, Claim::Retract { .. })
                && matches!(
                    record.disposition,
                    ClaimDisposition::Pending | ClaimDisposition::Accepted
                )
        });
        if !owned {
            self.reject(
                id,
                "only active claims from this lane can be retracted".into(),
                None,
                effects,
            );
            return;
        }
        self.revoke(target, "retracted by the adaptive lane", effects);
        self.resolve_dependents(target, effects);
        let dependents: Vec<_> = self
            .ledger
            .values()
            .filter_map(|record| match record.claim {
                Claim::Optimal { solution, .. }
                    if solution == target && record.disposition == ClaimDisposition::Accepted =>
                {
                    Some(record.id)
                }
                _ => None,
            })
            .collect();
        for dependent in dependents {
            self.revoke(dependent, "referenced solution was retracted", effects);
        }
        self.rebuild_math();
        self.accept(id, effects);
    }

    fn accept(&mut self, id: ClaimId, effects: &mut Vec<Effect>) {
        let record = self.ledger.get_mut(&id).expect("known claim");
        record.disposition = ClaimDisposition::Accepted;
        match record.claim {
            Claim::PrimalSolution { .. } => self.snapshot.statistics.accepted_solutions += 1,
            Claim::DualBound { .. } | Claim::Optimal { .. } => {
                self.snapshot.statistics.accepted_dual_bounds += 1;
            }
            _ => {}
        }
        let math = match record.source {
            Lane::Baseline => &mut self.baseline,
            Lane::Adaptive => &mut self.adaptive,
        };
        math.accept(record, self.config.objective_sense);
        effects.push(change(id, ClaimDisposition::Accepted));
    }

    fn reject(
        &mut self,
        id: ClaimId,
        detail: String,
        verification_error: Option<VerificationError>,
        effects: &mut Vec<Effect>,
    ) {
        let record = self.ledger.get_mut(&id).expect("known claim");
        record.disposition = ClaimDisposition::Rejected;
        record.detail = Some(detail.clone());
        if record.source == Lane::Adaptive
            && self.snapshot.phase == SessionPhase::Running
            && self.stop.is_none()
        {
            effects.push(self.feedback(FeedbackKind::RejectedClaim, detail, vec![id], Vec::new()));
        }
        effects.push(Effect::ClaimChanged {
            claim_id: id,
            disposition: ClaimDisposition::Rejected,
            verification_error,
        });
    }

    fn revoke(&mut self, id: ClaimId, detail: &str, effects: &mut Vec<Effect>) {
        let record = self.ledger.get_mut(&id).expect("known claim");
        record.disposition = ClaimDisposition::Revoked;
        record.detail = Some(detail.into());
        self.pending.remove(&id);
        self.snapshot.statistics.revoked_claims += 1;
        effects.push(change(id, ClaimDisposition::Revoked));
    }

    fn rebuild_math(&mut self) {
        self.baseline = LaneMath::default();
        self.adaptive = LaneMath::default();
        for record in self
            .ledger
            .values()
            .filter(|r| r.disposition == ClaimDisposition::Accepted)
        {
            let math = match record.source {
                Lane::Baseline => &mut self.baseline,
                Lane::Adaptive => &mut self.adaptive,
            };
            math.accept(record, self.config.objective_sense);
        }
    }

    fn stop(
        &mut self,
        reason: TerminationReason,
        elapsed_ms: u64,
        detail: Option<String>,
        effects: &mut Vec<Effect>,
    ) {
        if self.snapshot.phase != SessionPhase::Running || self.stop.is_some() {
            return;
        }
        let mut termination = Termination::new(reason, elapsed_ms);
        termination.detail = detail;
        self.stop = Some(termination);
        for (id, _) in std::mem::take(&mut self.pending) {
            self.reject(
                id,
                "verification did not finish within the active solve".into(),
                None,
                effects,
            );
            self.resolve_dependents(id, effects);
        }
    }

    fn reconsider(&mut self, effects: &mut Vec<Effect>) {
        let primal = self.best_primal();
        let baseline_conflict = self.conflict(self.baseline, primal);
        if baseline_conflict.is_some() && self.baseline_conflict.is_none() {
            self.snapshot.statistics.conflicts += 1;
        }
        self.baseline_conflict = baseline_conflict;
        if let Some(conflict) = self.conflict(self.adaptive, primal) {
            self.snapshot.statistics.conflicts += 1;
            let revoked: Vec<_> = self
                .ledger
                .values()
                .filter(|record| {
                    record.source == Lane::Adaptive
                        && record.claim.unchecked_math()
                        && matches!(
                            record.disposition,
                            ClaimDisposition::Accepted | ClaimDisposition::Pending
                        )
                })
                .map(|record| record.id)
                .collect();
            for &id in &revoked {
                self.revoke(id, conflict.detail, effects);
            }
            self.rebuild_math();
            effects.push(self.feedback(
                conflict.kind,
                conflict.detail.into(),
                conflict.claims,
                revoked,
            ));
        }

        let trust_agent = self.config.trust_policy == TrustPolicy::AgentTrusted;
        let mut dual = self.baseline.dual;
        if trust_agent
            && let Some(candidate) = self.adaptive.dual
            && dual.is_none_or(|best| candidate.value > best.value)
        {
            dual = Some(candidate);
        }
        let uncorrected_dual = dual;
        let mut corrected_dual = false;
        if self.baseline_conflict.is_none()
            && let (Some(primal), Some(dual)) = (primal, dual.as_mut())
            && dual.value > primal.bound.value
        {
            corrected_dual = true;
            dual.value = primal.bound.value;
            if !self.snapshot.effective.corrected_dual
                || self.snapshot.effective.dual != Some(self.original_bound(*dual))
            {
                effects.push(Effect::CorrectedDual {
                    claim_id: dual.claim_id,
                    reported: self.normalize(uncorrected_dual.expect("dual present").value),
                    effective: self.normalize(dual.value),
                });
            }
        }
        let gap = if self.baseline_conflict.is_some() {
            Gap::Unknown
        } else {
            relative_gap(
                primal.map(|p| p.bound.value).into(),
                dual.map(|d| d.value).into(),
            )
        };
        self.snapshot.effective = EffectiveBounds {
            primal: primal.map(|p| self.original_primal(p)),
            dual: dual.map(|d| self.original_bound(d)),
            gap,
            corrected_dual,
        };
        let baseline = self.baseline;
        let adaptive = self.adaptive;
        self.snapshot.baseline.primal = baseline.primal.map(|p| self.original_primal(p));
        self.snapshot.baseline.dual = baseline.dual.map(|d| self.original_bound(d));
        self.snapshot.baseline.conclusion = baseline.conclusion();
        self.snapshot.adaptive.primal = adaptive.primal.map(|p| self.original_primal(p));
        self.snapshot.adaptive.dual = adaptive.dual.map(|d| self.original_bound(d));
        self.snapshot.adaptive.conclusion = adaptive.conclusion();

        let decision = self.decide(primal, dual, gap, trust_agent);
        if !same_decision(self.snapshot.provisional.as_ref(), decision.as_ref()) {
            self.snapshot.provisional = decision;
        }
    }

    fn decide(
        &self,
        primal: Option<Incumbent>,
        dual: Option<AcceptedBound>,
        gap: Gap,
        trust_agent: bool,
    ) -> Option<Termination> {
        use TerminationReason as Reason;
        let at = self.snapshot.elapsed_ms.min(self.config.time_limit_ms);
        if let Some(conflict) = &self.baseline_conflict {
            let mut termination = Termination::new(Reason::Inconsistent, at)
                .supported_by(TrustLevel::SolverReported, conflict.claims.iter().copied());
            termination.detail = Some(conflict.detail.into());
            return Some(termination);
        }
        if let Some(stop) = &self.stop
            && stop.reason != Reason::TimeLimit
        {
            return Some(stop.clone());
        }
        let infeasible = self.baseline.infeasible.or(if trust_agent {
            self.adaptive.infeasible
        } else {
            None
        });
        if let Some(claim) = infeasible {
            return Some(
                Termination::new(Reason::Infeasible, at)
                    .supported_by(claim.trust, [claim.claim_id]),
            );
        }
        if let Some(claim) = self.baseline.unbounded {
            return Some(
                Termination::new(Reason::Unbounded, at).supported_by(claim.trust, [claim.claim_id]),
            );
        }
        if let (Some(primal), Some(dual)) = (primal, dual) {
            let compatible_optimal =
                matches!(self.ledger[&dual.claim_id].claim, Claim::Optimal { .. })
                    && !self.above(primal.bound.value, dual.value);
            let reason = if primal.bound.value == dual.value || compatible_optimal {
                Some(Reason::Optimal)
            } else if gap
                .finite()
                .is_some_and(|gap| gap <= self.config.relative_gap_limit)
            {
                Some(Reason::GapLimit)
            } else {
                None
            };
            if let Some(reason) = reason {
                return Some(
                    Termination::new(reason, at)
                        .supported_by(dual.trust, [primal.bound.claim_id, dual.claim_id]),
                );
            }
        }
        if let Some(stop) = &self.stop {
            return Some(stop.clone());
        }
        if self.snapshot.baseline.status.has_exited() && self.snapshot.adaptive.status.has_exited()
        {
            let limit = [self.snapshot.baseline.status, self.snapshot.adaptive.status]
                .contains(&LaneStatus::ResourceLimited);
            let reason = if limit {
                Reason::ResourceLimit
            } else {
                Reason::Exhausted
            };
            return Some(Termination::new(reason, at));
        }
        None
    }

    fn best_primal(&self) -> Option<Incumbent> {
        match (self.baseline.primal, self.adaptive.primal) {
            (Some(b), Some(a)) if a.bound.value < b.bound.value => Some(a),
            (b, a) => b.or(a),
        }
    }

    fn conflict(&self, lane: LaneMath, primal: Option<Incumbent>) -> Option<Conflict> {
        let unbounded = self.baseline.unbounded;
        if let Some(claim) = lane.infeasible {
            let other = primal
                .map(|p| p.bound.claim_id)
                .or(unbounded.map(|c| c.claim_id));
            if let Some(other) = other {
                return Some(Conflict {
                    kind: FeedbackKind::InfeasibilityConflict,
                    detail: "infeasibility contradicts a known feasible model",
                    claims: vec![claim.claim_id, other],
                });
            }
        }
        if let Some(dual) = lane.dual {
            if let Some(unbounded) = unbounded {
                return Some(Conflict {
                    kind: FeedbackKind::UnboundednessConflict,
                    detail: "a finite dual bound contradicts baseline unboundedness",
                    claims: vec![dual.claim_id, unbounded.claim_id],
                });
            }
            if let Some(primal) = primal
                && self.above(dual.value, primal.bound.value)
            {
                return Some(Conflict {
                    kind: FeedbackKind::BoundConflict,
                    detail: "the reported dual bound excludes a verified primal solution",
                    claims: vec![dual.claim_id, primal.bound.claim_id],
                });
            }
        }
        None
    }

    fn above(&self, a: Finite, b: Finite) -> bool {
        let (a, b) = (a.get(), b.get());
        a - b > self.config.tolerances.objective_margin(a, b)
    }

    fn normalize(&self, value: Finite) -> Finite {
        Finite::try_from(self.config.objective_sense.normalize(value.get())).expect("finite")
    }

    fn original_bound(&self, mut bound: AcceptedBound) -> AcceptedBound {
        bound.value = self.normalize(bound.value);
        bound
    }

    fn original_primal(&self, mut primal: Incumbent) -> Incumbent {
        primal.bound = self.original_bound(primal.bound);
        primal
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
                remaining_ms: self.snapshot.remaining_ms,
            },
        }
    }
}

struct Conflict {
    kind: FeedbackKind,
    detail: &'static str,
    claims: Vec<ClaimId>,
}

#[derive(Clone, Copy, Default)]
struct LaneMath {
    primal: Option<Incumbent>,
    dual: Option<AcceptedBound>,
    dual_is_optimal: bool,
    infeasible: Option<Conclusion>,
    optimal: Option<Conclusion>,
    unbounded: Option<Conclusion>,
}

impl LaneMath {
    fn accept(&mut self, record: &ClaimRecord, sense: crate::model::ObjectiveSense) {
        let bound = |value: Finite| AcceptedBound {
            value: Finite::try_from(sense.normalize(value.get())).expect("finite"),
            source: record.source,
            trust: record.trust,
            claim_id: record.id,
        };
        let conclusion = |kind| Conclusion {
            kind,
            trust: record.trust,
            claim_id: record.id,
        };
        match record.claim {
            Claim::PrimalSolution { .. } => {
                let solution: VerifiedSolution = record.verified.expect("accepted primal verified");
                let bound = bound(solution.quality.objective);
                if self.primal.is_none_or(|best| {
                    bound.value < best.bound.value
                        || (bound.value == best.bound.value && record.id < best.bound.claim_id)
                }) {
                    self.primal = Some(Incumbent { bound, solution });
                }
            }
            Claim::DualBound { value, .. } | Claim::Optimal { bound: value, .. } => {
                let candidate = bound(value);
                let optimal = matches!(record.claim, Claim::Optimal { .. });
                if self.dual.is_none_or(|best| {
                    candidate.value > best.value
                        || (candidate.value == best.value
                            && ((optimal && !self.dual_is_optimal)
                                || (optimal == self.dual_is_optimal && record.id < best.claim_id)))
                }) {
                    self.dual = Some(candidate);
                    self.dual_is_optimal = optimal;
                }
                if optimal && self.optimal.is_none_or(|old| record.id < old.claim_id) {
                    self.optimal = Some(conclusion(ConclusionKind::Optimal));
                }
            }
            Claim::Infeasible { .. } => {
                self.infeasible
                    .get_or_insert_with(|| conclusion(ConclusionKind::Infeasible));
            }
            Claim::Unbounded => {
                self.unbounded
                    .get_or_insert_with(|| conclusion(ConclusionKind::Unbounded));
            }
            Claim::Retract { .. } => {}
        }
    }

    fn conclusion(self) -> Option<Conclusion> {
        self.infeasible.or(self.unbounded).or(self.optimal)
    }
}

fn change(claim_id: ClaimId, disposition: ClaimDisposition) -> Effect {
    Effect::ClaimChanged {
        claim_id,
        disposition,
        verification_error: None,
    }
}

fn same_decision(old: Option<&Termination>, new: Option<&Termination>) -> bool {
    match (old, new) {
        (Some(old), Some(new)) => {
            old.reason == new.reason
                && old.supporting_claims == new.supporting_claims
                && old.trust == new.trust
                && old.detail == new.detail
        }
        (None, None) => true,
        _ => false,
    }
}
