use super::{Controller, Effect, FeedbackKind};
use crate::{
    ArtifactId,
    claim::TrustLevel,
    event::ModelBinding,
    proof::{self, GoalKind, ProofGoal, ProofState, ProofStatus, ReplayOutcome},
    state::{SessionPhase, Termination, TerminationReason},
};

impl Controller {
    pub(super) fn update_goal(&mut self, effects: &mut Vec<Effect>) {
        let goal = self.snapshot.provisional.as_ref().and_then(|decision| {
            if decision.trust != Some(TrustLevel::AgentReported) {
                return None;
            }
            let (kind, target, dual) = match decision.reason {
                TerminationReason::Optimal => {
                    let p = self.normalize(self.snapshot.effective.primal?.bound.value);
                    let t = proof::threshold(p, self.config.relative_gap_limit);
                    (
                        GoalKind::LowerBound,
                        Some(t.to_string()),
                        proof::display(&t).map(|d| self.normalize(d)),
                    )
                }
                TerminationReason::Infeasible => (GoalKind::Infeasible, None, None),
                TerminationReason::Unbounded => (GoalKind::Unbounded, None, None),
                _ => return None,
            };
            let goal_id = self.snapshot.last_event.0;
            Some(ProofGoal {
                goal_id,
                kind,
                target,
                dual,
                module: format!("RIFTGoal.G{goal_id}"),
                theorem: "solution".into(),
            })
        });
        let old = &self.snapshot.proof;
        if old.goal.as_ref().map(|g| (g.kind, &g.target))
            == goal.as_ref().map(|g| (g.kind, &g.target))
        {
            return;
        }
        if self.stop.is_some() {
            return;
        }
        effects.push(Effect::ProofGoalChanged { goal: goal.clone() });
        // A conflict already carries the revocation and the fresh snapshot.
        // Keep that diagnostic on the single latest-feedback channel.
        if goal.is_none()
            && !effects
                .iter()
                .any(|e| matches!(e, Effect::NotifyAdaptive { .. }))
        {
            effects.push(self.feedback(
                FeedbackKind::GoalWithdrawn,
                "Previous proof goal withdrawn. Check rift status --json.".into(),
                vec![],
                vec![],
            ));
        }
        self.snapshot.proof = ProofState {
            status: if goal.is_some() {
                ProofStatus::Preparing
            } else {
                ProofStatus::Idle
            },
            goal,
            attempts: old.attempts,
            preload_ms: old.preload_ms,
            ..Default::default()
        };
    }

    pub(super) fn goal_published(&mut self, id: u64, source_ms: u64, effects: &mut Vec<Effect>) {
        let proof = &mut self.snapshot.proof;
        if proof.id() != Some(id)
            || proof.status != ProofStatus::Preparing
            || proof.source_ms.is_some()
        {
            return;
        }
        proof.source_ms = Some(source_ms);
        let module = &proof.goal.as_ref().unwrap().module;
        let msg = format!(
            "Read goal {id} at \"$RIFT_API/../lean/RIFTGoal/G{id}.lean\" now. When proof.status is awaiting_proof, import {module} and prove theorem solution : RIFT.Goal baseModel.denote. Confirm binding.status is passed for this baseModel before submitting via rift proof finish ./olean."
        );
        effects.push(self.feedback(FeedbackKind::ProofGoal, msg, vec![], vec![]));
    }

    pub(super) fn reject_proof(&mut self, error: String, effects: &mut Vec<Effect>) {
        self.snapshot.proof.status = ProofStatus::Rejected;
        self.snapshot.proof.last_error = Some(error.clone());
        effects.push(self.feedback(FeedbackKind::ProofRejected, error, vec![], vec![]));
    }

    pub(super) fn submit_proof(&mut self, id: u64, revision: u64, snapshot: ArtifactId) {
        let proof = &mut self.snapshot.proof;
        if proof.id() != Some(id)
            || !proof.accepts()
            || !ModelBinding::for_proof(self.snapshot.binding.as_ref())
                .is_ok_and(|b| b.revision == revision)
        {
            return;
        }
        proof.status = ProofStatus::Replaying;
        proof.attempts += 1;
        proof.snapshot = Some(snapshot);
        proof.last_error = None;
        proof.replay = None;
    }

    pub(super) fn replay_completed(
        &mut self,
        goal_id: u64,
        attempt: u64,
        snapshot: ArtifactId,
        mut outcome: ReplayOutcome,
        effects: &mut Vec<Effect>,
    ) {
        let proof = &mut self.snapshot.proof;
        if proof.status != ProofStatus::Replaying
            || proof.id() != Some(goal_id)
            || proof.snapshot != Some(snapshot)
            || proof.attempts != attempt
        {
            return;
        }
        if outcome.error.is_none()
            && !ModelBinding::for_proof(self.snapshot.binding.as_ref()).is_ok_and(|b| {
                Some(b.revision) == outcome.binding_revision
                    && b.base_model_hash == outcome.base_model_hash
            })
        {
            outcome.error = Some(
                if self
                    .snapshot
                    .binding
                    .as_ref()
                    .is_some_and(|b| b.status == crate::event::BindingStatus::Translated)
                {
                    "binding_mismatch: submit the supplied BaseModel.olean unmodified.".into()
                } else {
                    "binding_mismatch: the submitted baseModel, module or dependencies differ from the passed binding. Rebuild the matching modules or bind the updated model and resubmit.".into()
                },
            );
        }
        if outcome.error.is_none()
            && (outcome.solver_dependencies.len() != outcome.solver_premise_count
                || outcome
                    .solver_dependencies
                    .iter()
                    .enumerate()
                    .any(|(i, d)| d.position != i + 1 || d.session_id != self.snapshot.session_id))
        {
            outcome.error = Some("solver_premise: missing or foreign session record".into());
        }
        let error = outcome.error.clone();
        proof.replay = Some(outcome);
        if let Some(error) = error {
            self.reject_proof(error, effects);
        } else {
            proof.status = ProofStatus::Verified;
        }
    }

    // Called after draining the inbox and checking any pending candidates. The original
    // claim stays in the ledger and lane view at its original trust and strength.
    pub(super) fn accept_proof(&mut self, termination: &mut Termination) {
        let state = &mut self.snapshot;
        let goal = state.proof.goal.as_ref().expect("verified goal");
        if goal.kind == GoalKind::LowerBound {
            let p = state.effective.primal.unwrap().bound.value;
            state.effective.dual = goal.dual.and_then(|value| {
                state
                    .adaptive
                    .dual
                    .map(|bound| crate::state::AcceptedBound {
                        value,
                        trust: TrustLevel::LeanReplayed,
                        ..bound
                    })
            });
            let normalized = self.config.objective_sense.normalize(p.get());
            state.effective.gap = proof::certified_gap(
                normalized.try_into().expect("finite primal"),
                goal.target.as_deref().expect("bound target"),
            );
            state.effective.corrected_dual = false;
        }
        state.proof_finished_ms = Some(state.elapsed_ms);
        state.adaptive.status = crate::state::LaneStatus::Completed;
        termination.trust = Some(TrustLevel::LeanReplayed);
        let count = state.proof.replay.as_ref().unwrap().solver_premise_count;
        let input = state.binding.as_ref().expect("verified input");
        let revision = input.revision;
        let origin = if input.status == crate::event::BindingStatus::Translated {
            "directly translated"
        } else {
            "bound"
        };
        termination.detail = Some(if count == 0 {
            format!(
                "independent Lean Replay of {} on {origin} baseModel revision {revision}",
                goal.module
            )
        } else {
            format!(
                "Lean Replay of {} on {origin} baseModel revision {revision} with {count} premises verified against session solver records",
                goal.module
            )
        });
    }

    pub(super) fn accepts_proof_event(&self) -> bool {
        !self.config.no_verify
            && self.snapshot.phase == SessionPhase::Running
            && self.stop.is_none()
    }
}
