use super::{Controller, Effect, FeedbackKind};
use crate::{
    ClaimId,
    bounds::{Finite, Gap, ObjectiveSense, relative_gap},
    claim::{Claim, ClaimRecord, TrustLevel},
    miplib::VerifiedSolution,
    state::{
        AcceptedBound, Conclusion, ConclusionKind, EffectiveBounds, Incumbent, LaneStatus,
        Termination, TerminationReason,
    },
};

impl Controller {
    pub(super) fn reconsider(&mut self, effects: &mut Vec<Effect>) {
        let primal = self.best_primal();
        let baseline_conflict = self.conflict(self.baseline, primal);
        if baseline_conflict.is_some() && self.baseline_conflict.is_none() {
            self.snapshot.statistics.conflicts += 1;
        }
        self.baseline_conflict = baseline_conflict;
        self.invalidate(effects);
        while let Some(conflict) = self
            .conflict(self.adaptive, primal)
            .or_else(|| self.adaptive_unbounded_conflict())
        {
            self.snapshot.statistics.conflicts += 1;
            let id = conflict.claims[0];
            self.revoke(id, conflict.detail, effects);
            if let Some(p) = self.strict_best()
                && (conflict.kind == FeedbackKind::InfeasibilityConflict
                    || self
                        .proof
                        .numbers
                        .get(&id)
                        .is_some_and(|d| d > &self.proof.numbers[&p]))
                && matches!(
                    conflict.kind,
                    FeedbackKind::BoundConflict | FeedbackKind::InfeasibilityConflict
                )
            {
                effects.push(Effect::ClaimRefuted {
                    claim_id: id,
                    witness: p,
                });
            }
            self.rebuild_math();
            effects.push(self.feedback(
                conflict.kind,
                conflict.detail.into(),
                conflict.claims,
                vec![id],
            ));
        }
        let mut dual = self.baseline.dual;
        if let Some(candidate) = self.adaptive.dual
            && dual.is_none_or(|best| {
                self.proof.numbers[&candidate.claim_id] > self.proof.numbers[&best.claim_id]
            })
        {
            dual = Some(candidate);
        }
        if let Some((bound, claim_id)) = self.certified_bound()
            && dual.is_none_or(|best| bound >= self.proof.numbers[&best.claim_id])
        {
            dual = Some(crate::state::AcceptedBound {
                value: crate::exact::display(&bound).expect("validated finite bound"),
                trust: TrustLevel::VeriftAccepted,
                source: crate::state::Source::Verift,
                claim_id,
            });
        }
        let uncorrected_dual = dual;
        let mut corrected_dual = false;
        if self.baseline_conflict.is_none()
            && let (Some(primal), Some(dual)) = (primal, dual.as_mut())
            && dual.trust != TrustLevel::VeriftAccepted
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

        self.snapshot.proof_window = primal.map(|p| self.proof_window(p.bound.claim_id));
        let decision = self.decide(primal, effects);
        // Only a VERIFT optimum selects the proof's supporting witness.
        // A cancellation or a native decision keeps the search incumbent.
        if let Some(t) = &decision
            && t.basis == crate::proof::Basis::Verift
            && t.reason == TerminationReason::Optimal
            && let [id] = t.supporting_claims.as_slice()
        {
            if primal.is_none_or(|p| p.bound.claim_id != *id) {
                let mut witness = LaneMath::default();
                witness.accept(&self.ledger[id], self.config.objective_sense, &self.proof);
                self.snapshot.effective.primal = witness.primal.map(|p| self.original_primal(p));
            }
            self.snapshot.effective.gap = Gap::Finite(Finite::ZERO);
        }
        if !same_decision(self.snapshot.provisional.as_ref(), decision.as_ref()) {
            self.snapshot.provisional = decision;
        }
    }

    fn decide(
        &mut self,
        primal: Option<Incumbent>,
        effects: &mut Vec<Effect>,
    ) -> Option<Termination> {
        use TerminationReason as Reason;
        let at = self.snapshot.elapsed_ms.min(self.config.time_limit_ms);
        if let Some(conflict) = &self.baseline_conflict {
            let mut termination = Termination::new(Reason::Inconsistent, at)
                .supported_by(TrustLevel::SolverReported, conflict.claims.iter().copied());
            termination.detail = Some(conflict.detail.into());
            return Some(termination);
        }
        let proof = self.proof_decision(primal, at);
        if proof
            .as_ref()
            .is_some_and(|t| t.reason == Reason::Inconsistent)
        {
            return proof;
        }
        if let Some(stop) = &self.stop
            && (stop.reason != Reason::TimeLimit || self.proof.interrupted_check)
        {
            return Some(stop.clone());
        }
        let infeasible = self.baseline.infeasible;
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
        if let (Some(primal), Some(dual)) = (primal, self.baseline.dual) {
            let compatible_optimal =
                matches!(self.ledger[&dual.claim_id].claim, Claim::Optimal { .. })
                    && !Self::above(primal.bound.value, dual.value);
            let reason = if self.proof.numbers[&primal.bound.claim_id]
                <= self.proof.numbers[&dual.claim_id]
                || compatible_optimal
            {
                Some(Reason::Optimal)
            } else if self.proof.numbers[&dual.claim_id]
                >= crate::exact::threshold(
                    &self.proof.numbers[&primal.bound.claim_id],
                    &self.proof.eps,
                )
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
        if proof.is_some() {
            return proof;
        }
        if let Some(stop) = &self.stop {
            return Some(stop.clone());
        }
        self.issue(primal, effects);
        if !self.proof_busy()
            && self.pending.is_empty()
            && self.snapshot.baseline.status.has_exited()
            && self.snapshot.adaptive.status.has_exited()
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
            (Some(b), Some(a))
                if self.proof.numbers[&a.bound.claim_id]
                    < self.proof.numbers[&b.bound.claim_id] =>
            {
                Some(a)
            }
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
                && (Self::above(dual.value, primal.bound.value)
                    || (dual.trust == TrustLevel::AgentReported
                        && self.proof.witnesses.keys().any(|id| {
                            self.proof.strict.contains(id)
                                && self.ledger[id].disposition
                                    == crate::claim::ClaimDisposition::Accepted
                                && self.proof.numbers[&dual.claim_id] > self.proof.numbers[id]
                        })))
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

    fn adaptive_unbounded_conflict(&self) -> Option<Conflict> {
        let unbounded = self.adaptive.unbounded?;
        let other = [self.baseline, self.adaptive]
            .into_iter()
            .find_map(|lane| {
                lane.infeasible
                    .map(|claim| claim.claim_id)
                    .or_else(|| lane.dual.map(|bound| bound.claim_id))
            })?;
        Some(Conflict {
            kind: FeedbackKind::UnboundednessConflict,
            detail: "the agent's unboundedness claim contradicts infeasibility or a finite dual bound",
            claims: vec![unbounded.claim_id, other],
        })
    }

    pub(super) fn above(a: Finite, b: Finite) -> bool {
        let (a, b) = (a.get(), b.get());
        // Compare floating-point solver bounds in original objective units.
        a - b > 1e-7_f64.max(1e-14 * a.abs().max(b.abs()))
    }

    pub(super) fn normalize(&self, value: Finite) -> Finite {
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
}

pub(super) struct Conflict {
    kind: FeedbackKind,
    detail: &'static str,
    claims: Vec<ClaimId>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct LaneMath {
    pub(super) primal: Option<Incumbent>,
    pub(super) dual: Option<AcceptedBound>,
    dual_is_optimal: bool,
    pub(super) infeasible: Option<Conclusion>,
    optimal: Option<Conclusion>,
    pub(super) unbounded: Option<Conclusion>,
}

impl LaneMath {
    pub(super) fn accept(
        &mut self,
        record: &ClaimRecord,
        sense: ObjectiveSense,
        gate: &super::proof::Gate,
    ) {
        let bound = |value: Finite| AcceptedBound {
            value: Finite::try_from(sense.normalize(value.get())).expect("finite"),
            source: if gate.witnesses.contains_key(&record.id) {
                crate::state::Source::Witness
            } else {
                record.source.into()
            },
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
                    gate.numbers[&record.id] < gate.numbers[&best.bound.claim_id]
                        || (gate.numbers[&record.id] == gate.numbers[&best.bound.claim_id]
                            && record.id < best.bound.claim_id)
                }) {
                    self.primal = Some(Incumbent { bound, solution });
                }
            }
            Claim::DualBound { value, .. } | Claim::Optimal { bound: value, .. } => {
                let candidate = bound(value);
                let optimal = matches!(record.claim, Claim::Optimal { .. });
                if self.dual.is_none_or(|best| {
                    gate.numbers[&record.id] > gate.numbers[&best.claim_id]
                        || (gate.numbers[&record.id] == gate.numbers[&best.claim_id]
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
            Claim::Unbounded { .. } => {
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

fn same_decision(old: Option<&Termination>, new: Option<&Termination>) -> bool {
    match (old, new) {
        (Some(old), Some(new)) => {
            old.reason == new.reason
                && old.supporting_claims == new.supporting_claims
                && old.trust == new.trust
                && old.detail == new.detail
                && old.basis == new.basis
                && old.receipt_id == new.receipt_id
        }
        (None, None) => true,
        _ => false,
    }
}
