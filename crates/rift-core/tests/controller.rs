use proptest::prelude::*;
use rift_core::{
    ArtifactId, ClaimId, ModelId, SessionId,
    bounds::{Bound, Finite, Gap, ObjectiveSense, relative_gap},
    claim::{Claim, ClaimDisposition, TrustLevel},
    controller::{Controller, Effect, FeedbackKind},
    event::{BindingStatus, Event, EventEnvelope, Lane, LaneExit, LaneExitKind, ModelBinding},
    miplib::{SolutionQuality, VerificationResult, VerifiedSolution},
    proof::{ProofStatus, ReplayOutcome},
    state::{ControllerConfig, SessionPhase, TerminationReason},
};

struct Run {
    config: ControllerConfig,
    id: SessionId,
    controller: Controller,
    journal: Vec<(EventEnvelope, Vec<Effect>)>,
    elapsed: u64,
}

fn number(value: f64) -> Finite {
    value.try_into().unwrap()
}

fn solved_bound(value: f64) -> Claim {
    Claim::DualBound {
        value: number(value),
    }
}

fn artifact() -> ArtifactId {
    ArtifactId::of(b"test archive")
}

fn binding(revision: u64, status: BindingStatus) -> ModelBinding {
    ModelBinding {
        revision,
        module: "BaseModel".into(),
        declaration: "baseModel".into(),
        status,
        detail: String::new(),
        snapshot: artifact(),
        base_model_hash: (status == BindingStatus::Passed)
            .then(|| ArtifactId::of(b"checked model")),
    }
}

fn agent_bound(value: f64) -> Claim {
    Claim::DualBound {
        value: number(value),
    }
}

impl Run {
    fn new(sense: ObjectiveSense, gap: f64) -> Self {
        Self::with_mode(sense, gap, false)
    }

    fn with_mode(sense: ObjectiveSense, gap: f64, no_verify: bool) -> Self {
        let config = ControllerConfig {
            no_baseline: false,
            no_verify,
            model_id: ModelId::of(b"controller fixture"),
            objective_sense: sense,
            relative_gap_limit: number(gap),
            time_limit_ms: 1_000,
        };
        let id = SessionId(uuid::Uuid::nil());
        let mut run = Self {
            controller: Controller::new(id, config.clone()).unwrap(),
            config,
            id,
            journal: vec![],
            elapsed: 0,
        };
        run.event(Event::SessionStarted);
        run.event(Event::LaneStarted {
            lane: Lane::Baseline,
        });
        run.event(Event::LaneStarted {
            lane: Lane::Adaptive,
        });
        run
    }

    fn min() -> Self {
        Self::new(ObjectiveSense::Minimize, 0.0)
    }

    fn event(&mut self, event: Event) -> Vec<Effect> {
        let envelope = self.controller.envelope(event, self.elapsed);
        let effects = self.controller.apply(envelope.clone()).unwrap();
        self.journal.push((envelope, effects.clone()));
        self.elapsed += 1;
        effects
    }

    fn claim(&mut self, lane: Lane, claim: Claim) -> ClaimId {
        self.event(Event::ClaimReceived { lane, claim });
        ClaimId(self.controller.snapshot().last_event.0)
    }

    fn pending_primal(&mut self, lane: Lane, value: f64) -> (ClaimId, Event) {
        let artifact = ArtifactId::of(&value.to_le_bytes());
        let id = self.claim(lane, Claim::PrimalSolution { solution: artifact });
        let result = VerificationResult::Accepted {
            solution: VerifiedSolution {
                model_id: self.config.model_id,
                artifact_id: artifact,
                quality: SolutionQuality {
                    objective: number(value),
                    max_bound_violation: Finite::ZERO,
                    max_row_violation: Finite::ZERO,
                    max_integrality_violation: Finite::ZERO,
                },
            },
        };
        (
            id,
            Event::SolutionVerified {
                claim_id: id,
                submitted_artifact: artifact,
                result,
            },
        )
    }

    fn primal(&mut self, lane: Lane, value: f64) -> ClaimId {
        let (id, event) = self.pending_primal(lane, value);
        self.event(event);
        id
    }

    fn exit(&mut self, lane: Lane, kind: LaneExitKind) {
        self.event(Event::LaneExited {
            lane,
            exit: LaneExit {
                kind,
                native_status: None,
                detail: None,
            },
        });
    }

    fn ready_goal(&mut self) -> u64 {
        let goal_id = self.controller.snapshot().proof.id().unwrap();
        if self.controller.snapshot().proof.status == ProofStatus::Preparing {
            self.event(Event::ProofGoalPublished {
                goal_id,
                source_ms: 1,
            });
            self.event(Event::ProofGoalReady {
                goal_id,
                goal_ms: 2,
            });
        }
        goal_id
    }

    fn submission(&mut self) -> Event {
        let goal_id = self.ready_goal();
        if self.controller.snapshot().binding.is_none() {
            self.event(Event::BindingUpdated {
                binding: binding(1, BindingStatus::Passed),
            });
        }
        let bound = self.controller.snapshot().binding.clone().unwrap();
        let snapshot = artifact();
        self.event(Event::ProofSubmitted {
            goal_id,
            binding_revision: bound.revision,
            snapshot,
        });
        let proof = &self.controller.snapshot().proof;
        assert_eq!(proof.status, ProofStatus::Replaying);
        Event::ReplayCompleted {
            goal_id,
            attempt: proof.attempts,
            snapshot,
            outcome: ReplayOutcome {
                binding_revision: Some(bound.revision),
                base_model_hash: bound.base_model_hash,
                ..Default::default()
            },
        }
    }

    fn finish(&mut self, reason: TerminationReason) {
        let effects = if self.controller.snapshot().phase == SessionPhase::Finalizing {
            self.journal.last().unwrap().1.clone()
        } else if self.controller.can_commit() {
            self.event(Event::CommitDecision)
        } else {
            assert_eq!(
                self.controller
                    .snapshot()
                    .provisional
                    .as_ref()
                    .unwrap()
                    .reason,
                reason
            );
            let event = self.submission();
            self.event(event);
            self.event(Event::CommitDecision)
        };
        assert!(effects.iter().any(|effect| matches!(
            effect, Effect::BeginFinalization { termination } if termination.reason == reason
        )));
        assert_eq!(self.controller.snapshot().phase, SessionPhase::Finalizing);
        self.event(Event::FinalizationCompleted);
        let result = self.controller.result().unwrap();
        assert_eq!(result.status, reason);
        result.validate_evidence(Some(&self.config)).unwrap();
    }
}

#[test]
fn a_disabled_baseline_is_absent_from_the_first_snapshot_and_rejects_events() {
    let mut run = Run::min();
    run.config.no_baseline = true;
    let mut controller = Controller::new(run.id, run.config).unwrap();
    let initial = controller.snapshot();
    assert_eq!(
        initial.baseline.status,
        rift_core::state::LaneStatus::Disabled
    );
    assert!(initial.baseline.exit.is_none());
    controller
        .apply(controller.envelope(Event::SessionStarted, 0))
        .unwrap();
    let before = controller.snapshot().clone();
    for event in [
        Event::LaneStarted {
            lane: Lane::Baseline,
        },
        Event::ClaimReceived {
            lane: Lane::Baseline,
            claim: agent_bound(1.),
        },
        Event::BaselineStatusReported {
            native_status: "optimal".into(),
        },
    ] {
        assert!(controller.apply(controller.envelope(event, 1)).is_err());
        assert_eq!(controller.snapshot(), &before);
    }
}

#[test]
fn gap_handles_unknown_zero_and_opposite_signs() {
    let bound = |x| Bound::Finite(number(x));
    assert_eq!(relative_gap(Bound::Unknown, bound(0.0)), Gap::Unknown);
    assert_eq!(
        relative_gap(bound(0.0), bound(0.0)),
        Gap::Finite(Finite::ZERO)
    );
    assert_eq!(relative_gap(bound(0.0), bound(-1.0)), Gap::Infinite);
    assert_eq!(
        relative_gap(bound(4.0), bound(-2.0)),
        Gap::Finite(number(1.5))
    );
    assert_eq!(
        relative_gap(bound(-4.0), bound(-8.0)),
        Gap::Finite(number(1.0))
    );
    assert_eq!(
        relative_gap(bound(f64::MAX), bound(-f64::MAX)),
        Gap::Finite(number(2.0))
    );
    assert_eq!(relative_gap(bound(1.0), bound(2.0)), Gap::Unknown);
    assert!(Finite::try_from(f64::NAN).is_err());
    assert!(Finite::try_from(f64::INFINITY).is_err());
}

#[test]
fn either_lane_can_complete_first_with_correct_provenance() {
    for (lane, trust) in [
        (Lane::Baseline, TrustLevel::SolverReported),
        (Lane::Adaptive, TrustLevel::LeanReplayed),
    ] {
        let mut run = Run::min();
        let primal = run.primal(lane, 8.0);
        let final_bound = match lane {
            Lane::Baseline => Claim::Optimal {
                solution: primal,
                bound: number(8.0),
            },
            Lane::Adaptive => agent_bound(8.0),
        };
        let dual = run.claim(lane, final_bound);
        run.finish(TerminationReason::Optimal);
        let result = run.controller.result().unwrap();
        assert_eq!(result.primal_source, Some(lane));
        assert_eq!(result.primal_trust, Some(TrustLevel::MiplibVerified));
        assert_eq!(result.dual_trust, Some(trust));
        assert_eq!(result.termination.supporting_claims, [primal, dual]);
    }
}

#[test]
fn combines_claims_in_both_directions() {
    let mut run = Run::min();
    run.primal(Lane::Adaptive, 9.0);
    run.claim(Lane::Baseline, solved_bound(9.0));
    run.finish(TerminationReason::Optimal);
    let result = run.controller.result().unwrap();
    assert_eq!(result.primal_source, Some(Lane::Adaptive));
    assert_eq!(result.dual_source, Some(Lane::Baseline));
    let mut run = Run::min();
    run.primal(Lane::Baseline, 9.0);
    run.claim(Lane::Adaptive, agent_bound(9.0));
    run.finish(TerminationReason::Optimal);
    assert_eq!(
        run.controller.result().unwrap().termination.trust,
        Some(TrustLevel::LeanReplayed)
    );
}

#[test]
fn maximization_at_the_gap_tolerance_is_optimal_and_preserves_the_gap() {
    let mut run = Run::new(ObjectiveSense::Maximize, 0.02);
    run.primal(Lane::Baseline, 99.0);
    run.claim(Lane::Baseline, solved_bound(104.0));
    let primal = run.primal(Lane::Adaptive, 100.0);
    assert!(run.controller.snapshot().provisional.is_none());
    let dual = run.claim(Lane::Adaptive, agent_bound(102.0));
    assert!(!run.controller.can_commit());
    run.finish(TerminationReason::Optimal);
    let result = run.controller.result().unwrap();
    assert_eq!(result.objective_sense, ObjectiveSense::Maximize);
    assert_eq!(result.primal_bound, Some(number(100.0)));
    assert_eq!(result.dual_bound, Some(number(102.0)));
    assert_eq!(result.relative_gap, Some(number(0.02)));
    assert_eq!(result.termination.trust, Some(TrustLevel::LeanReplayed));
    assert_eq!(result.termination.supporting_claims, [primal, dual]);
    let json = serde_json::to_value(result).unwrap();
    assert_eq!(json["status"], "optimal");
    assert_eq!(json["termination"]["reason"], "optimal");
}

#[test]
fn baseline_optimal_claims_use_the_configured_gap_tolerance() {
    let mut run = Run::new(ObjectiveSense::Minimize, 0.02);
    let solution = run.primal(Lane::Baseline, 100.0);
    let optimal = |bound| Claim::Optimal {
        solution,
        bound: number(bound),
    };
    let wide = run.claim(Lane::Baseline, optimal(97.99));
    assert_eq!(
        run.controller.claim(wide).unwrap().disposition,
        ClaimDisposition::Rejected
    );
    assert!(run.controller.snapshot().provisional.is_none());
    let dual = run.claim(Lane::Baseline, optimal(99.0));
    run.finish(TerminationReason::Optimal);
    let result = run.controller.result().unwrap();
    assert_eq!(result.relative_gap, Some(number(0.01)));
    assert_eq!(result.termination.trust, Some(TrustLevel::SolverReported));
    assert_eq!(result.termination.supporting_claims, [solution, dual]);
}

#[test]
fn only_the_controller_can_conclude_adaptive_optimality() {
    let mut run = Run::min();
    let solution = run.primal(Lane::Adaptive, 8.0);
    let id = run.claim(
        Lane::Adaptive,
        Claim::Optimal {
            solution,
            bound: number(8.0),
        },
    );
    assert_eq!(
        run.controller.claim(id).unwrap().disposition,
        ClaimDisposition::Rejected
    );
    assert!(run.controller.snapshot().provisional.is_none());
    run.claim(Lane::Adaptive, agent_bound(8.0));
    run.finish(TerminationReason::Optimal);
}

#[test]
fn an_agent_report_can_support_unbounded_termination() {
    let mut run = Run::min();
    let claim = run.claim(Lane::Adaptive, Claim::Unbounded);
    run.finish(TerminationReason::Unbounded);
    let termination = run.controller.result().unwrap().termination;
    assert_eq!(termination.trust, Some(TrustLevel::LeanReplayed));
    assert_eq!(termination.supporting_claims, [claim]);
}

#[test]
fn baseline_claims_refute_agent_unboundedness_in_either_arrival_order() {
    for baseline in [solved_bound(8.0), Claim::Infeasible] {
        for baseline_first in [true, false] {
            let mut run = Run::min();
            let unbounded = Claim::Unbounded;
            let (agent_id, baseline_id) = if baseline_first {
                let id = run.claim(Lane::Baseline, baseline.clone());
                (run.claim(Lane::Adaptive, unbounded), id)
            } else {
                let id = run.claim(Lane::Adaptive, unbounded);
                (id, run.claim(Lane::Baseline, baseline.clone()))
            };
            assert_eq!(
                run.controller.claim(agent_id).unwrap().disposition,
                if baseline_first && matches!(baseline, Claim::Infeasible) {
                    ClaimDisposition::Rejected
                } else {
                    ClaimDisposition::Revoked
                }
            );
            assert_eq!(
                run.controller.claim(baseline_id).unwrap().disposition,
                ClaimDisposition::Accepted
            );
            assert!(
                run.controller
                    .snapshot()
                    .provisional
                    .as_ref()
                    .is_none_or(|termination| {
                        termination.reason != TerminationReason::Unbounded
                    })
            );
        }
    }
}

#[test]
fn conflicting_agent_bounds_are_revoked_and_verified_solutions_remain() {
    let mut run = Run::min();
    let primal = run.primal(Lane::Adaptive, 100.0);
    run.claim(Lane::Baseline, solved_bound(80.0));
    let weak = run.claim(Lane::Adaptive, agent_bound(90.0));
    let bad = run.claim(Lane::Adaptive, agent_bound(101.0));
    for id in [weak, bad] {
        assert_eq!(
            run.controller.claim(id).unwrap().disposition,
            ClaimDisposition::Revoked
        );
    }
    assert_eq!(
        run.controller.claim(primal).unwrap().disposition,
        ClaimDisposition::Accepted
    );
    assert_eq!(
        run.controller.snapshot().effective.dual.unwrap().value,
        number(80.0)
    );
    let effects = &run.journal.last().unwrap().1;
    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::NotifyAdaptive { feedback }
            if feedback.kind == FeedbackKind::BoundConflict
                && feedback.revoked_claims == [weak, bad]
                && feedback.current_primal == Some(number(100.0))
                && feedback.current_dual == Some(number(80.0))
    )));
    assert!(!run.controller.can_commit());
}

#[test]
fn pending_solution_can_refute_infeasible_before_commit() {
    let mut run = Run::min();
    let (_, verification) = run.pending_primal(Lane::Baseline, 100.0);
    let infeasible = run.claim(Lane::Adaptive, Claim::Infeasible);
    assert_eq!(
        run.controller
            .snapshot()
            .provisional
            .as_ref()
            .unwrap()
            .reason,
        TerminationReason::Infeasible
    );
    assert!(!run.controller.can_commit());
    run.event(Event::CommitDecision);
    assert_eq!(run.controller.snapshot().phase, SessionPhase::Running);
    run.event(verification);
    assert_eq!(
        run.controller.claim(infeasible).unwrap().disposition,
        ClaimDisposition::Revoked
    );
    assert!(run.controller.snapshot().provisional.is_none());
}

#[test]
fn pending_optimal_only_becomes_accepted_after_its_solution() {
    let mut run = Run::min();
    let (solution, verification) = run.pending_primal(Lane::Baseline, 7.0);
    let optimal = run.claim(
        Lane::Baseline,
        Claim::Optimal {
            solution,
            bound: number(7.0),
        },
    );
    assert_eq!(
        run.controller.claim(optimal).unwrap().disposition,
        ClaimDisposition::Pending
    );
    assert!(!run.controller.can_commit());
    run.event(verification);
    run.finish(TerminationReason::Optimal);
}

#[test]
fn better_queued_solution_refutes_the_bound_underlying_adaptive_optimality() {
    let mut run = Run::min();
    let (better, verification) = run.pending_primal(Lane::Baseline, 10.0);
    run.primal(Lane::Adaptive, 11.0);
    let dual = run.claim(Lane::Adaptive, agent_bound(11.0));
    assert!(!run.controller.can_commit());
    run.event(verification);
    assert!(run.controller.snapshot().provisional.is_none());
    assert_eq!(
        run.controller
            .snapshot()
            .effective
            .primal
            .unwrap()
            .bound
            .claim_id,
        better
    );
    assert_eq!(
        run.controller.claim(dual).unwrap().disposition,
        ClaimDisposition::Revoked
    );
}

#[test]
fn conflicts_with_verified_solutions_are_explicit_even_for_baseline() {
    for contradiction in [solved_bound(101.0), Claim::Infeasible] {
        let mut run = Run::min();
        let solution = run.primal(Lane::Adaptive, 100.0);
        let conflict = run.claim(Lane::Baseline, contradiction);
        run.finish(TerminationReason::Inconsistent);
        let result = run.controller.result().unwrap();
        assert_eq!(result.termination.supporting_claims, [conflict, solution]);
        assert_eq!(result.gap, Gap::Unknown);
        assert_eq!(result.statistics.conflicts, 1);
    }
}

#[test]
fn small_crossings_are_clamped_and_audited() {
    let mut run = Run::min();
    run.primal(Lane::Baseline, 100.0);
    let dual = run.claim(Lane::Baseline, solved_bound(100.0 + 1e-9));
    assert!(run.journal.last().unwrap().1.iter().any(|effect| matches!(
        effect, Effect::CorrectedDual { claim_id, effective, .. } if *claim_id == dual && *effective == number(100.0)
    )));
    run.finish(TerminationReason::Optimal);
}

#[test]
fn retraction_restores_older_bounds_and_recomputes_the_result() {
    let mut run = Run::min();
    let older = run.claim(Lane::Adaptive, agent_bound(90.0));
    let latest = run.claim(Lane::Adaptive, agent_bound(92.0));
    run.claim(Lane::Adaptive, Claim::Retract { claim_id: latest });
    assert_eq!(
        run.controller.snapshot().effective.dual.unwrap().claim_id,
        older
    );
    let primal = run.primal(Lane::Adaptive, 90.0);
    assert!(run.controller.snapshot().provisional.is_some());
    assert!(!run.controller.can_commit());
    run.claim(Lane::Adaptive, Claim::Retract { claim_id: primal });
    assert_eq!(
        run.controller.claim(primal).unwrap().disposition,
        ClaimDisposition::Revoked
    );
    assert!(run.controller.snapshot().effective.primal.is_none());
    assert!(!run.controller.can_commit());
    assert_eq!(
        run.controller.snapshot().effective.dual.unwrap().claim_id,
        older
    );
}

#[test]
fn baseline_channel_cannot_use_adaptive_solution_or_be_retracted_by_agent() {
    let mut run = Run::min();
    let primal = run.primal(Lane::Adaptive, 100.0);
    let optimal = run.claim(
        Lane::Baseline,
        Claim::Optimal {
            solution: primal,
            bound: number(100.0),
        },
    );
    let dual = run.claim(Lane::Baseline, solved_bound(80.0));
    let retraction = run.claim(Lane::Adaptive, Claim::Retract { claim_id: dual });
    for id in [optimal, retraction] {
        assert_eq!(
            run.controller.claim(id).unwrap().disposition,
            ClaimDisposition::Rejected
        );
    }
    assert_eq!(
        run.controller.claim(dual).unwrap().disposition,
        ClaimDisposition::Accepted
    );
}

#[test]
fn crash_of_one_lane_allows_the_other_to_solve_or_both_to_exhaust() {
    for (winner, loser) in [
        (Lane::Baseline, Lane::Adaptive),
        (Lane::Adaptive, Lane::Baseline),
    ] {
        let mut run = Run::min();
        run.exit(loser, LaneExitKind::Failed);
        assert!(!run.controller.can_commit());
        run.claim(winner, Claim::Infeasible);
        run.finish(TerminationReason::Infeasible);
    }
    let mut run = Run::min();
    run.exit(Lane::Baseline, LaneExitKind::Failed);
    run.exit(Lane::Adaptive, LaneExitKind::Completed);
    run.finish(TerminationReason::Exhausted);
}

#[test]
fn deadline_discards_unfinished_verifications_and_late_claims() {
    let mut run = Run::min();
    let (primal, verification) = run.pending_primal(Lane::Baseline, 100.0);
    run.claim(Lane::Baseline, solved_bound(100.0));
    run.elapsed = run.config.time_limit_ms;
    run.event(verification);
    let late = run.claim(Lane::Adaptive, Claim::Infeasible);
    for id in [primal, late] {
        assert_eq!(
            run.controller.claim(id).unwrap().disposition,
            ClaimDisposition::Rejected
        );
    }
    run.finish(TerminationReason::TimeLimit);
    assert_eq!(run.controller.result().unwrap().elapsed_seconds, 1.0);
}

#[test]
fn cancellation_closes_math_and_preserves_prior_artifacts() {
    let mut run = Run::min();
    let earlier = run.primal(Lane::Adaptive, 17.0);
    run.event(Event::CancellationRequested);
    run.event(Event::CommitDecision);
    let late = run.claim(Lane::Adaptive, agent_bound(17.0));
    run.event(Event::FinalizationCompleted);
    assert_eq!(
        run.controller.result().unwrap().status,
        TerminationReason::Cancelled
    );
    assert_eq!(
        run.controller.claim(earlier).unwrap().disposition,
        ClaimDisposition::Accepted
    );
    assert_eq!(
        run.controller.claim(late).unwrap().disposition,
        ClaimDisposition::Rejected
    );
}

proptest! {
    #[test]
    fn replay_and_accepted_claim_invariants(
        operations in prop::collection::vec((0u8..8, -6i32..7, any::<bool>()), 0..45),
        maximize in any::<bool>(),
    ) {
        let sense = if maximize { ObjectiveSense::Maximize } else { ObjectiveSense::Minimize };
        let mut run = Run::new(sense, 0.0);
        for (kind, value, baseline) in operations {
            let lane = if baseline { Lane::Baseline } else { Lane::Adaptive };
            match kind {
                0 => { run.primal(lane, f64::from(value)); }
                1 | 2 => { run.claim(lane, Claim::DualBound { value: number(f64::from(value)) }); }
                3 => { run.claim(lane, Claim::Infeasible); }
                4 => {
                    let target = run.controller.claims().filter(|c| c.source == Lane::Adaptive)
                        .map(|c| c.id).last();
                    if let Some(claim_id) = target {
                        run.claim(Lane::Adaptive, Claim::Retract { claim_id });
                    }
                }
                5 => {
                    let (id, verification) = run.pending_primal(lane, f64::from(value));
                    run.claim(lane, Claim::Optimal { solution: id, bound: number(f64::from(value)) });
                    run.event(verification);
                }
                6 if run.controller.can_commit() => {
                    run.event(Event::CommitDecision);
                    break;
                }
                7 => run.exit(lane, LaneExitKind::Failed),
                _ => {}
            }
        }
        if run.controller.snapshot().phase == SessionPhase::Finalizing {
            run.event(Event::FinalizationCompleted);
        }
        for record in run.controller.claims() {
            if record.disposition == ClaimDisposition::Accepted
                && matches!(record.claim, Claim::PrimalSolution { .. })
            {
                prop_assert_eq!(record.trust, TrustLevel::MiplibVerified);
                prop_assert!(record.verified.is_some());
            }
            if record.disposition == ClaimDisposition::Accepted
                && let Claim::Optimal { solution, .. } = record.claim
            {
                prop_assert_eq!(run.controller.claim(solution).unwrap().disposition, ClaimDisposition::Accepted);
            }
        }
        if let Some(result) = run.controller.result() {
            for id in &result.termination.supporting_claims {
                prop_assert_eq!(run.controller.claim(*id).unwrap().disposition, ClaimDisposition::Accepted);
            }
            if result.status == TerminationReason::Optimal {
                prop_assert!(result.relative_gap.unwrap().get() <= 1e-7);
                prop_assert!(result.primal_bound.is_some() && result.dual_bound.is_some());
            }
        }
        let mut replay = Controller::new(run.id, run.config).unwrap();
        for (envelope, effects) in run.journal {
            let json = serde_json::to_vec(&envelope).unwrap();
            let decoded = serde_json::from_slice(&json).unwrap();
            prop_assert_eq!(replay.apply(decoded).unwrap(), effects);
        }
        prop_assert_eq!(replay.snapshot(), run.controller.snapshot());
        prop_assert_eq!(replay.result(), run.controller.result());
        prop_assert!(replay.claims().eq(run.controller.claims()));
    }
}

#[test]
fn no_submission_without_a_goal() {
    let mut run = Run::min();
    run.claim(Lane::Adaptive, agent_bound(80.0));
    assert!(run.controller.snapshot().proof.goal.is_none());
    run.primal(Lane::Baseline, 100.0);
    run.event(Event::ProofSubmitted {
        binding_revision: 1,
        goal_id: 1,
        snapshot: artifact(),
    });
    run.event(Event::CommitDecision);
    assert_eq!(run.controller.snapshot().proof.status, ProofStatus::Idle);
    assert!(!run.controller.can_commit());
    assert!(run.controller.result().is_none());
}

#[test]
fn exact_goals_certify_only_the_threshold_in_original_units() {
    use ObjectiveSense::*;
    for (sense, p, d, target) in [
        (Minimize, 100.0, 99.99, "9999/100"),
        (Minimize, -100.0, -100.01, "-10001/100"),
        (Maximize, 100.0, 100.01, "-10001/100"),
        (Maximize, -100.0, -99.99, "9999/100"),
        (Maximize, 0.0, 0.0, "0"),
        (Minimize, 0.0, 0.0, "0"),
    ] {
        let mut run = Run::new(sense, 0.0001);
        run.primal(Lane::Baseline, p);
        run.claim(Lane::Adaptive, agent_bound(d - sense.normalize(0.000001)));
        assert!(run.controller.snapshot().proof.goal.is_none());
        run.claim(Lane::Adaptive, agent_bound(d));
        let goal = run.controller.snapshot().proof.goal.clone().unwrap();
        assert_eq!(goal.target.as_deref(), Some(target));
        let reported = run.claim(Lane::Adaptive, agent_bound(p));
        assert_eq!(run.controller.snapshot().proof.id(), Some(goal.goal_id));
        assert!(!run.controller.can_commit());
        run.finish(TerminationReason::Optimal);
        let result = run.controller.result().unwrap();
        assert_eq!(result.dual_bound, Some(number(d)));
        assert_eq!(result.dual_trust, Some(TrustLevel::LeanReplayed));
        assert_eq!(
            result.relative_gap,
            Some(number(if p == 0.0 { 0.0 } else { 0.0001 }))
        );
        assert_eq!(result.adaptive.dual_bound, Some(number(p)));
        assert_eq!(
            run.controller.claim(reported).unwrap().trust,
            TrustLevel::AgentReported
        );
        assert_eq!(result.proof.status, ProofStatus::Verified);
        assert!(result.proof_finished_ms.is_some());
    }
}

#[test]
fn incomplete_solver_premises_never_finish_adaptive() {
    let mut run = Run::min();
    run.claim(Lane::Adaptive, Claim::Infeasible);
    let mut reply = run.submission();
    if let Event::ReplayCompleted { outcome, .. } = &mut reply {
        outcome.solver_premise_count = 1;
    }
    run.event(reply);
    assert_eq!(
        run.controller.snapshot().proof.status,
        ProofStatus::Rejected
    );
    assert!(run.controller.snapshot().proof_finished_ms.is_none());
    assert!(!run.controller.can_commit());
    let complete = run.submission();
    run.event(complete);
    run.finish(TerminationReason::Infeasible);
}

#[test]
fn failed_replay_allows_retry_but_ignores_late_results() {
    let mut run = Run::min();
    let claim = run.claim(Lane::Adaptive, Claim::Infeasible);
    let mut reply = run.submission();
    let stale = reply.clone();
    if let Event::ReplayCompleted { outcome, .. } = &mut reply {
        outcome.error = Some("forbidden_axiom: sorryAx".into());
    }
    let effects = run.event(reply);
    assert!(effects.iter().any(|e| matches!(e, Effect::NotifyAdaptive { feedback } if feedback.kind == FeedbackKind::ProofRejected)));
    assert_eq!(
        run.controller.snapshot().proof.status,
        ProofStatus::Rejected
    );
    assert_eq!(
        run.controller.claim(claim).unwrap().disposition,
        ClaimDisposition::Accepted
    );
    assert!(run.controller.snapshot().proof_finished_ms.is_none());
    let success = run.submission();
    run.event(stale);
    let mut wrong = success.clone();
    if let Event::ReplayCompleted { snapshot, .. } = &mut wrong {
        *snapshot = ArtifactId::of(b"another");
    }
    run.event(wrong);
    assert!(!run.controller.can_commit());
    run.event(success);
    run.finish(TerminationReason::Infeasible);
    assert_eq!(run.controller.snapshot().proof.attempts, 2);
}

#[test]
fn publish_once_before_compilation_and_ignore_stale_objects() {
    let mut run = Run::min();
    let claim = run.claim(Lane::Adaptive, Claim::Infeasible);
    let goal_id = run.controller.snapshot().proof.id().unwrap();
    let published = Event::ProofGoalPublished {
        goal_id,
        source_ms: 1,
    };
    let ready = Event::ProofGoalReady {
        goal_id,
        goal_ms: 42,
    };
    let notified = |effects: &[Effect]| {
        effects.iter().any(|e| {
            matches!(e,
        Effect::NotifyAdaptive { feedback } if feedback.kind == FeedbackKind::ProofGoal)
        })
    };
    assert!(notified(&run.event(published.clone())));
    assert!(!notified(&run.event(published.clone())));
    run.event(Event::ProofSubmitted {
        binding_revision: 1,
        goal_id,
        snapshot: artifact(),
    });
    assert!(!run.controller.snapshot().proof.accepts());
    assert_eq!(run.controller.snapshot().proof.attempts, 0);
    run.event(Event::ReplayPreloaded { preload_ms: 7 });
    run.claim(Lane::Adaptive, Claim::Retract { claim_id: claim });
    run.claim(Lane::Adaptive, Claim::Infeasible);
    assert!(!notified(&run.event(published)));
    assert!(!notified(&run.event(ready)));
    let proof = &run.controller.snapshot().proof;
    assert!(proof.source_ms.is_none() && proof.goal_ms.is_none());
    assert_eq!(proof.preload_ms, Some(7));
    let goal_id = proof.id().unwrap();
    assert!(notified(&run.event(Event::ProofGoalPublished {
        goal_id,
        source_ms: 0
    })));
    let effects = run.event(Event::ProofGoalReady {
        goal_id,
        goal_ms: 13,
    });
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::NotifyAdaptive { .. }))
    );
    assert!(run.controller.snapshot().proof.accepts());
}

#[test]
fn failed_background_compilation_reports_error_and_blocks_submission() {
    let mut run = Run::min();
    run.claim(Lane::Adaptive, Claim::Infeasible);
    let goal_id = run.controller.snapshot().proof.id().unwrap();
    run.event(Event::ProofGoalPublished {
        goal_id,
        source_ms: 1,
    });
    let effects = run.event(Event::ProofGoalFailed {
        goal_id,
        error: "goal_error".into(),
    });
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::NotifyAdaptive { feedback }
        if feedback.kind == FeedbackKind::ProofRejected))
    );
    run.event(Event::ProofGoalReady {
        goal_id,
        goal_ms: 42,
    });
    assert_eq!(
        run.controller.snapshot().proof.status,
        ProofStatus::Rejected
    );
    assert!(!run.controller.snapshot().proof.accepts());
}

#[test]
fn retraction_conflict_and_changed_threshold_invalidate_replay() {
    let mut run = Run::new(ObjectiveSense::Minimize, 0.02);
    run.primal(Lane::Baseline, 100.0);
    let claim = run.claim(Lane::Adaptive, agent_bound(98.0));
    let late = run.submission();
    let old = run.controller.snapshot().proof.id();
    run.primal(Lane::Adaptive, 99.0);
    assert_ne!(old, run.controller.snapshot().proof.id());
    run.event(late);
    assert_eq!(
        run.controller.snapshot().proof.status,
        ProofStatus::Preparing
    );
    let late = run.submission();
    run.claim(Lane::Adaptive, Claim::Retract { claim_id: claim });
    run.claim(Lane::Adaptive, agent_bound(98.0));
    run.event(late);
    assert_eq!(
        run.controller.snapshot().proof.status,
        ProofStatus::Preparing
    );
    let verified = run.submission();
    let (_, pending) = run.pending_primal(Lane::Adaptive, 90.0);
    run.event(verified);
    assert!(!run.controller.can_commit());
    run.event(pending);
    assert!(run.controller.snapshot().proof.id().is_none());
    assert!(!run.controller.can_review());
}

#[test]
fn replay_does_not_hold_up_baseline_or_override_stops() {
    for reason in [
        TerminationReason::Optimal,
        TerminationReason::Unbounded,
        TerminationReason::Infeasible,
        TerminationReason::Cancelled,
        TerminationReason::TimeLimit,
    ] {
        let mut run = Run::min();
        let claim = match reason {
            TerminationReason::Optimal => {
                run.primal(Lane::Adaptive, 3.0);
                agent_bound(3.0)
            }
            TerminationReason::Unbounded => Claim::Unbounded,
            _ => Claim::Infeasible,
        };
        run.claim(Lane::Adaptive, claim.clone());
        let late = run.submission();
        match reason {
            TerminationReason::Cancelled => {
                run.event(Event::CancellationRequested);
            }
            TerminationReason::TimeLimit => {
                run.elapsed = run.config.time_limit_ms;
            }
            _ => {
                run.claim(Lane::Baseline, claim);
                assert_eq!(
                    run.controller.result().unwrap().termination.trust,
                    Some(TrustLevel::SolverReported)
                );
            }
        }
        run.event(late);
        if run.controller.result().is_none() {
            run.finish(reason);
        }
        let result = run.controller.result().unwrap();
        assert_eq!(result.status, reason);
        assert_eq!(result.proof.status, ProofStatus::Interrupted);
        assert!(result.proof_finished_ms.is_none());
    }
}

#[test]
fn only_baselines_own_dual_can_close_the_run_before_finish() {
    for sense in [ObjectiveSense::Minimize, ObjectiveSense::Maximize] {
        let mut run = Run::new(sense, 0.01);
        let primal = run.primal(Lane::Adaptive, 100.0);
        run.claim(Lane::Baseline, solved_bound(100.0 - sense.normalize(10.0)));
        run.claim(Lane::Adaptive, agent_bound(100.0));
        assert_eq!(run.controller.snapshot().phase, SessionPhase::Running);
        assert!(!run.controller.can_review());
        let dual = run.claim(Lane::Baseline, solved_bound(100.0 - sense.normalize(1.0)));
        let result = run.controller.result().unwrap();
        assert_eq!(result.status, TerminationReason::Optimal);
        assert_eq!(result.proof_finished_ms, None);
        assert_eq!(result.termination.trust, Some(TrustLevel::SolverReported));
        assert_eq!(result.termination.supporting_claims, [primal, dual]);
        assert_eq!(result.dual_source, Some(Lane::Baseline));
        assert_eq!(result.dual_trust, Some(TrustLevel::SolverReported));
        assert_eq!(result.adaptive.dual_bound, Some(number(100.0)));
        assert_eq!(result.relative_gap, Some(number(0.01)));
    }
}

#[test]
fn baseline_conclusion_cancels_pending_checks() {
    for (claim, reason) in [
        (Claim::Infeasible, TerminationReason::Infeasible),
        (Claim::Unbounded, TerminationReason::Unbounded),
    ] {
        let mut run = Run::min();
        let (pending, verified) = run.pending_primal(Lane::Adaptive, 2.0);
        run.claim(Lane::Baseline, claim);
        assert_eq!(run.controller.result().unwrap().status, reason);
        run.event(verified);
        assert_eq!(
            run.controller.claim(pending).unwrap().disposition,
            ClaimDisposition::Rejected
        );
        assert_eq!(run.controller.snapshot().pending_verifications, 0);
        assert_eq!(run.controller.result().unwrap().primal_bound, None);
    }
}

#[test]
fn adaptive_submission_requires_the_latest_passed_base_model() {
    let mut run = Run::min();
    run.claim(Lane::Adaptive, Claim::Infeasible);
    let goal_id = run.ready_goal();
    let submit = |binding_revision| Event::ProofSubmitted {
        goal_id,
        binding_revision,
        snapshot: artifact(),
    };
    run.event(submit(1));
    for b in [
        binding(1, BindingStatus::Checking),
        ModelBinding {
            declaration: "unrelated".into(),
            ..binding(1, BindingStatus::Passed)
        },
        binding(1, BindingStatus::Failed),
        binding(2, BindingStatus::Interrupted),
        ModelBinding {
            base_model_hash: None,
            ..binding(3, BindingStatus::Passed)
        },
        ModelBinding {
            declaration: "other".into(),
            ..binding(4, BindingStatus::Passed)
        },
        binding(5, BindingStatus::Checking),
        binding(2, BindingStatus::Passed),
    ] {
        run.event(Event::BindingUpdated { binding: b });
        run.event(submit(
            run.controller.snapshot().binding.as_ref().unwrap().revision,
        ));
        assert_eq!(run.controller.snapshot().proof.attempts, 0);
        assert!(!run.controller.can_commit());
    }
    run.event(Event::BindingUpdated {
        binding: binding(5, BindingStatus::Passed),
    });
    run.event(submit(4));
    assert_eq!(run.controller.snapshot().proof.attempts, 0);
    run.finish(TerminationReason::Infeasible);
    assert_eq!(
        run.controller
            .result()
            .unwrap()
            .proof
            .replay
            .unwrap()
            .binding_revision,
        Some(5)
    );
}

#[test]
fn replay_must_return_the_bound_identity_and_revision() {
    let mut run = Run::min();
    run.claim(Lane::Adaptive, Claim::Unbounded);
    for (revision, hash) in [
        (Some(1), None),
        (Some(1), Some(artifact())),
        (Some(2), binding(1, BindingStatus::Passed).base_model_hash),
    ] {
        let mut event = run.submission();
        let Event::ReplayCompleted { outcome, .. } = &mut event else {
            unreachable!()
        };
        outcome.base_model_hash = hash;
        outcome.binding_revision = revision;
        run.event(event);
        let proof = &run.controller.snapshot().proof;
        assert_eq!(proof.status, ProofStatus::Rejected);
        assert!(
            proof
                .last_error
                .as_ref()
                .unwrap()
                .contains("binding_mismatch")
        );
        assert!(run.controller.snapshot().proof_finished_ms.is_none());
        assert!(!run.controller.can_commit());
    }
    run.finish(TerminationReason::Unbounded);
}

#[test]
fn rebinding_invalidates_running_and_verified_proofs_even_if_the_hash_is_unchanged() {
    for verified in [false, true] {
        let mut run = Run::min();
        run.claim(Lane::Adaptive, Claim::Infeasible);
        let late = run.submission();
        if verified {
            run.event(late.clone());
            assert!(run.controller.can_commit());
        }
        run.event(Event::BindingUpdated {
            binding: binding(2, BindingStatus::Checking),
        });
        assert_eq!(
            run.controller.snapshot().proof.status,
            ProofStatus::Rejected
        );
        run.event(late.clone());
        assert!(!run.controller.can_commit());
        run.event(Event::BindingUpdated {
            binding: binding(2, BindingStatus::Passed),
        });
        let current = run.submission();
        run.event(late);
        run.event(Event::BindingUpdated {
            binding: binding(1, BindingStatus::Passed),
        });
        assert_eq!(
            run.controller.snapshot().proof.status,
            ProofStatus::Replaying
        );
        run.event(current);
        run.finish(TerminationReason::Infeasible);
        assert_eq!(
            run.controller
                .result()
                .unwrap()
                .proof
                .replay
                .unwrap()
                .binding_revision,
            Some(2)
        );
    }
}

#[test]
fn baseline_can_finish_during_binding() {
    for claim in [solved_bound(3.0), Claim::Infeasible, Claim::Unbounded] {
        let mut run = Run::min();
        run.event(Event::BindingUpdated {
            binding: binding(1, BindingStatus::Checking),
        });
        if matches!(claim, Claim::DualBound { .. }) {
            run.primal(Lane::Adaptive, 3.0);
        }
        run.claim(Lane::Baseline, claim);
        let result = run.controller.result().unwrap();
        assert_eq!(result.termination.trust, Some(TrustLevel::SolverReported));
        assert_eq!(result.binding.unwrap().status, BindingStatus::Interrupted);
        assert!(result.proof_finished_ms.is_none());
    }
}

#[path = "controller/no_verify.rs"]
mod no_verify;
#[path = "controller/recovery.rs"]
mod recovery;

#[test]
fn result_evidence_rejects_stale_bindings_foreign_dependencies_and_changed_targets() {
    use rift_core::result::SolveResult;
    let mut run = Run::new(ObjectiveSense::Maximize, 0.0001);
    run.primal(Lane::Baseline, 100.);
    run.claim(Lane::Adaptive, agent_bound(100.));
    run.finish(TerminationReason::Optimal);
    let original = run.controller.result().unwrap();
    let roundtrip: SolveResult =
        serde_json::from_slice(&serde_json::to_vec(&original).unwrap()).unwrap();
    assert_eq!(original, roundtrip);
    roundtrip.validate_evidence(Some(&run.config)).unwrap();
    let reject = |change: fn(&mut SolveResult)| {
        let mut changed = original.clone();
        change(&mut changed);
        assert!(
            changed.validate_evidence(Some(&run.config)).is_err(),
            "{changed:?}"
        );
    };
    reject(|r| r.binding.as_mut().unwrap().revision += 1);
    reject(|r| r.proof.replay.as_mut().unwrap().base_model_hash = Some(artifact()));
    reject(|r| r.binding.as_mut().unwrap().status = BindingStatus::Failed);
    reject(|r| r.proof.replay.as_mut().unwrap().error = Some("rejected".into()));
    reject(|r| r.proof.goal.as_mut().unwrap().target = Some("-100".into()));
    reject(|r| r.proof.goal.as_mut().unwrap().goal_id += 1);
    reject(|r| r.proof.goal.as_mut().unwrap().dual = Some(number(100.)));
    reject(|r| r.proof.replay.as_mut().unwrap().solver_premise_count += 1);
    reject(|r| r.proof.replay.as_mut().unwrap().native_axiom_count += 1);
    reject(|r| r.model_id = ModelId::of(b"other"));
    reject(|r| r.no_verify = true);
    reject(|r| r.proof_finished_ms = None);
    reject(|r| r.termination.supporting_claims.clear());
    reject(|r| r.dual_trust = Some(TrustLevel::AgentReported));
    let mut foreign = original.clone();
    let replay = foreign.proof.replay.as_mut().unwrap();
    replay.solver_dependencies.push(
        serde_json::from_value(serde_json::json!({
            "position":1,"kind":"lower_bound","session_id":uuid::Uuid::new_v4(),
            "request_id":"example","solver":"highs","solver_version":"fixture",
            "native_status":"optimal","sense":"minimize","offset":"0","model_hash":"1",
            "backend_model_hash":"2","adapter_hash":"3","native_hash":"4","receipt_hash":"5",
            "model_key":"6","snapshot_hash":"7","registration_ms":1,"expansion_ms":1
        }))
        .unwrap(),
    );
    replay.solver_premise_count = 1;
    assert!(foreign.validate_evidence(Some(&run.config)).is_err());
    foreign.proof.replay.as_mut().unwrap().solver_dependencies[0].session_id = foreign.session_id;
    foreign.validate_evidence(Some(&run.config)).unwrap();
}
