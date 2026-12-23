use super::{Controller, Effect, FeedbackKind};
use crate::{
    ClaimId,
    bounds::{Bound, Finite, Gap, ObjectiveSense, relative_gap},
    claim::{Claim, ClaimDisposition, ClaimRecord, TrustLevel},
    event::Lane,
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
        if let Some(conflict) = self
            .conflict(self.adaptive, primal)
            .or_else(|| self.adaptive_unbounded_conflict())
        {
            self.snapshot.statistics.conflicts += 1;
            let revoked: Vec<_> = self
                .ledger
                .values()
                .filter(|record| {
                    record.source == Lane::Adaptive
                        && matches!(
                            record.claim,
                            Claim::DualBound { .. } | Claim::Infeasible | Claim::Unbounded
                        )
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

        let baseline_end = if self.stop.is_none() && self.baseline_conflict.is_none() {
            self.baseline_decision(primal)
        } else {
            None
        };
        // Keep the agent's provisional value in its lane. A Baseline result must
        // carry the bound that actually supports its decision.
        let mut dual = self.baseline.dual;
        if baseline_end.is_none()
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
        } else if self.config.no_verify
            && let (Some(p), Some(d)) = (primal, dual)
            && d.source == Lane::Adaptive
        {
            crate::proof::reported_gap(p.bound.value, d.value)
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

        // An Adaptive bound may improve the displayed gap, but cannot trigger
        // Baseline's early exit. Only a checked incumbent and Baseline's own
        // dual, in the same normalized direction, qualify.
        if let Some(termination) = baseline_end {
            self.snapshot.provisional = None;
            self.stop(termination.reason, termination.elapsed_ms, None, effects);
            self.begin_finalization(termination, effects);
            return;
        }
        let decision = self.decide(primal);
        if !same_decision(self.snapshot.provisional.as_ref(), decision.as_ref()) {
            self.snapshot.provisional = decision;
        }
        if !self.config.no_verify {
            self.update_goal(effects);
        }
        // CommitDecision also re-evaluates the outcome before committing.
        if self.recovery.is_some() {
            self.snapshot.pending_verifications = self.pending.len();
            self.check_recovery(effects);
        }
    }

    fn baseline_decision(&self, primal: Option<Incumbent>) -> Option<Termination> {
        let at = self.snapshot.elapsed_ms;
        for (claim, reason) in [
            (self.baseline.infeasible, TerminationReason::Infeasible),
            (self.baseline.unbounded, TerminationReason::Unbounded),
        ] {
            if let Some(claim) = claim {
                return Some(
                    Termination::new(reason, at).supported_by(claim.trust, [claim.claim_id]),
                );
            }
        }
        let (p, d) = (primal?.bound, self.baseline.dual?);
        // A larger crossing was already handled by the conflict check.
        let gap = relative_gap(
            Bound::Finite(p.value),
            Bound::Finite(if d.value > p.value { p.value } else { d.value }),
        );
        let native_optimal = self.baseline.dual_is_optimal && !Self::above(p.value, d.value);
        (gap.within(self.config.relative_gap_limit) || native_optimal).then(|| {
            Termination::new(TerminationReason::Optimal, at)
                .supported_by(d.trust, [p.claim_id, d.claim_id])
        })
    }

    fn decide(&self, primal: Option<Incumbent>) -> Option<Termination> {
        use TerminationReason as Reason;
        let at = self.snapshot.elapsed_ms.min(self.config.time_limit_ms);
        if let Some(conflict) = &self.baseline_conflict {
            let mut termination = Termination::new(Reason::Inconsistent, at)
                .supported_by(TrustLevel::SolverReported, conflict.claims.iter().copied());
            termination.detail = Some(conflict.detail.into());
            return Some(termination);
        }
        if let Some(stop) = &self.stop {
            return Some(stop.clone());
        }
        // An accepted report can outlive its sender while a candidate is checked.
        let adaptive = self.adaptive_decision(primal, at);
        if self.config.no_verify && adaptive.is_some() {
            return adaptive;
        }
        if self.snapshot.baseline.status.has_exited()
            && self.snapshot.adaptive.status.has_exited()
            && !matches!(
                self.snapshot.proof.status,
                crate::proof::ProofStatus::Replaying | crate::proof::ProofStatus::Verified
            )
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
        adaptive
    }

    fn adaptive_decision(&self, primal: Option<Incumbent>, at: u64) -> Option<Termination> {
        use TerminationReason as Reason;
        if let Some(claim) = self.adaptive.infeasible {
            return Some(
                Termination::new(Reason::Infeasible, at)
                    .supported_by(claim.trust, [claim.claim_id]),
            );
        }
        if let Some(claim) = self.adaptive.unbounded {
            return Some(
                Termination::new(Reason::Unbounded, at).supported_by(claim.trust, [claim.claim_id]),
            );
        }
        if let (Some(primal), Some(dual)) = (primal, self.adaptive.dual)
            && crate::proof::closes(
                primal.bound.value,
                dual.value,
                self.config.relative_gap_limit,
            )
        {
            return Some(
                Termination::new(Reason::Optimal, at)
                    .supported_by(dual.trust, [primal.bound.claim_id, dual.claim_id]),
            );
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
                && Self::above(dual.value, primal.bound.value)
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
    primal: Option<Incumbent>,
    dual: Option<AcceptedBound>,
    dual_is_optimal: bool,
    infeasible: Option<Conclusion>,
    optimal: Option<Conclusion>,
    unbounded: Option<Conclusion>,
}

impl LaneMath {
    pub(super) fn accept(&mut self, record: &ClaimRecord, sense: ObjectiveSense) {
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
            Claim::Infeasible => {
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
