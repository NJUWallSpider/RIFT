//! Relationships between saved fields that JSON Schema cannot compare.
//! These checks never rerun a solver or certify a proof from untrusted bytes.
use super::{BEST_SOLUTION, SolveResult, schema_version};
use crate::{
    bounds::Finite,
    claim::TrustLevel,
    event::Lane,
    proof::{self, GoalKind, ProofStatus},
    state::{ControllerConfig, LaneStatus, TerminationReason},
};

impl SolveResult {
    /// Check an archived result, including its exact goal if the run settings
    /// are available. An interrupted or superseded goal is historical only.
    pub fn validate_evidence(&self, config: Option<&ControllerConfig>) -> Result<(), &'static str> {
        let baseline = &self.baseline;
        let disabled = baseline.status == LaneStatus::Disabled;
        if self.schema_version != schema_version(disabled)
            || self.adaptive.status == LaneStatus::Disabled
        {
            return Err("schema_version inconsistent with lane status");
        }
        if disabled
            && (baseline.backend.is_some()
                || baseline.native_exit.is_some()
                || baseline.native_status.is_some()
                || baseline.goal.is_some()
                || baseline.primal_bound.is_some()
                || baseline.dual_bound.is_some()
                || self.dual_source == Some(Lane::Baseline)
                || self.primal_source == Some(Lane::Baseline)
                || self.termination.trust == Some(TrustLevel::SolverReported)
                || self.dual_trust == Some(TrustLevel::SolverReported))
        {
            return Err("unexpected evidence from disabled baseline");
        }
        if let Some(c) = config {
            if c.model_id != self.model_id {
                return Err("manifest model_id mismatch");
            }
            if self.no_verify != c.no_verify
                || disabled != c.no_baseline
                || self.objective_sense != c.objective_sense
                || c.relative_gap_limit.get() < 0.
            {
                return Err("result and manifest settings disagree");
            }
        }
        if self.status != self.termination.reason || self.relative_gap != self.gap.finite() {
            return Err("inconsistent result status or gap");
        }
        match self.solution_artifact.as_deref() {
            Some(BEST_SOLUTION)
                if self.solution_hash.is_some()
                    && self.primal_trust == Some(TrustLevel::MiplibVerified)
                    && self.primal_source.is_some()
                    && self.primal_bound.is_some() => {}
            None if self.solution_hash.is_none()
                && self.primal_bound.is_none()
                && self.primal_trust.is_none()
                && self.primal_source.is_none() => {}
            _ => return Err("invalid solution_artifact, solution_hash or primal evidence"),
        }
        if self.termination.trust == Some(TrustLevel::AgentReported) && !self.no_verify {
            return Err("an unverified report cannot end a verified run");
        }
        if self.no_verify
            && (self.binding.is_some()
                || self.proof.status != ProofStatus::Idle
                || self.proof.attempts != 0
                || self.proof.goal.is_some()
                || self.proof.replay.is_some())
        {
            return Err("proof state inconsistent with no_verify");
        }
        let accepted = self.termination.trust == Some(TrustLevel::LeanReplayed);
        if accepted != self.proof_finished_ms.is_some()
            || (!accepted && self.dual_trust == Some(TrustLevel::LeanReplayed))
        {
            return Err("proof_finished_ms or dual_trust inconsistent with termination");
        }
        if accepted {
            self.validate_proof(config)?;
        }
        Ok(())
    }

    fn validate_proof(&self, config: Option<&ControllerConfig>) -> Result<(), &'static str> {
        let goal = self.proof.goal.as_ref().ok_or("missing proof goal")?;
        let replay = self.proof.replay.as_ref().ok_or("missing proof replay")?;
        if self.no_verify
            || self.proof.status != ProofStatus::Verified
            || replay.error.is_some()
            || self.termination.supporting_claims.is_empty()
            || self.proof.attempts == 0
            || self.proof.snapshot.is_none()
            || self.proof.last_error.is_some()
            || replay.native_axiom_count != replay.native_axioms.len()
        {
            return Err("incomplete evidence for a Lean decision");
        }
        replay.check_context(self.binding.as_ref(), self.session_id)?;
        if goal.goal_id == 0
            || goal.module != format!("RIFTGoal.G{}", goal.goal_id)
            || goal.theorem != "solution"
        {
            return Err("proof goal identity mismatch");
        }
        match (self.status, goal.kind) {
            (TerminationReason::Infeasible, GoalKind::Infeasible)
            | (TerminationReason::Unbounded, GoalKind::Unbounded)
                if goal.target.is_none() && goal.dual.is_none() =>
            {
                Ok(())
            }
            (TerminationReason::Optimal, GoalKind::LowerBound) => {
                let p = self.primal_bound.ok_or("missing primal for proof goal")?;
                if goal.target.is_none()
                    || goal.dual != self.dual_bound
                    || (goal.dual.is_some()
                        && (self.dual_trust != Some(TrustLevel::LeanReplayed)
                            || self.dual_source != Some(Lane::Adaptive)))
                {
                    return Err("proof goal and certified bound differ");
                }
                if let Some(config) = config {
                    let normalize = |x: Finite| {
                        Finite::try_from(self.objective_sense.normalize(x.get()))
                            .expect("negation preserves finite values")
                    };
                    let target = proof::threshold(normalize(p), config.relative_gap_limit);
                    let text = target.to_string();
                    if goal.target.as_ref() != Some(&text)
                        || goal.dual != proof::display(&target).map(normalize)
                        || self.gap != proof::certified_gap(normalize(p), &text)
                    {
                        return Err("proof goal differs from the recorded primal and gap limit");
                    }
                }
                Ok(())
            }
            _ => Err("proof goal does not support the recorded termination"),
        }
    }
}
