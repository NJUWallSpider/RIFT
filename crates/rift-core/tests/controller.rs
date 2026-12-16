use proptest::prelude::*;
use rift_core::{
    ArtifactId, ClaimId, ModelId, SessionId,
    bounds::{Bound, Finite, Gap, ObjectiveSense, relative_gap},
    claim::{Claim, ClaimDisposition, TrustLevel},
    controller::{Controller, Effect, FeedbackKind},
    event::{Event, EventEnvelope, Lane, LaneExit, LaneExitKind},
    miplib::{SolutionQuality, VerificationResult, VerifiedSolution},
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
        evidence: None,
    }
}

fn evidence() -> ArtifactId {
    ArtifactId::of(b"test evidence")
}

fn agent_bound(value: f64) -> Claim {
    Claim::DualBound {
        value: number(value),
        evidence: Some(evidence()),
    }
}

impl Run {
    fn new(sense: ObjectiveSense, gap: f64) -> Self {
        let config = ControllerConfig {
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
        let result = VerificationResult::Checked {
            exact_objective: value.to_string(),
            strict: true,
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

    fn floating_primal(&mut self, lane: Lane, value: f64) -> ClaimId {
        let (id, mut event) = self.pending_primal(lane, value);
        let Event::SolutionVerified {
            result: VerificationResult::Checked { strict, .. },
            ..
        } = &mut event
        else {
            unreachable!()
        };
        *strict = false;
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

    fn attempt(&mut self) -> rift_core::proof::Attempt {
        let attempt = rift_core::proof::Attempt {
            goal: self.controller.snapshot().proof.goal.as_ref().unwrap().id,
            id: format!("A{}", self.elapsed),
            snapshot: evidence(),
        };
        self.event(Event::ProofSubmitted {
            attempt: attempt.clone(),
        });
        attempt
    }
    fn direct(&mut self, requested: Option<&str>) -> rift_core::proof::Attempt {
        let id = format!("direct-{}", self.elapsed);
        self.event(Event::ProofOffered {
            attempt_id: id.clone(),
            snapshot: evidence(),
            requested: requested.map(str::to_owned),
        });
        assert!(self.controller.attempt_pending(&id));
        rift_core::proof::Attempt {
            id,
            goal: self.controller.snapshot().last_event.0,
            snapshot: evidence(),
        }
    }
    fn checked(&mut self, attempt: rift_core::proof::Attempt, proved: Option<&str>) {
        let receipt = rift_core::proof::Receipt {
            attempt: attempt.clone(),
            receipt_id: "fixture".into(),
            proved: proved.map(str::to_owned),
            level: "KERNEL".into(),
            receipt: "receipt.json".into(),
            bundle: "bundle".into(),
            dependencies: Default::default(),
            policy: Default::default(),
            toolchain: Default::default(),
        };
        self.event(Event::ProofChecked {
            attempt,
            receipt: Some(Box::new(receipt)),
            diagnostic: None,
        });
    }
    fn prove(&mut self, proved: Option<&str>) {
        assert!(!self.controller.can_commit());
        let a = self.attempt();
        self.checked(a, proved)
    }

    fn finish(&mut self, reason: TerminationReason) {
        assert!(self.controller.can_commit());
        let effects = self.event(Event::CommitDecision);
        assert!(effects.iter().any(|effect| matches!(
            effect, Effect::BeginFinalization { termination } if termination.reason == reason
        )));
        assert_eq!(self.controller.snapshot().phase, SessionPhase::Finalizing);
        self.event(Event::FinalizationCompleted);
        assert_eq!(self.controller.result().unwrap().status, reason);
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
        (Lane::Adaptive, TrustLevel::VeriftAccepted),
    ] {
        let mut run = Run::min();
        let primal = run.primal(lane, 8.0);
        let final_bound = match lane {
            Lane::Baseline => Claim::Optimal {
                solution: primal,
                bound: number(8.0),
                evidence: None,
            },
            Lane::Adaptive => agent_bound(8.0),
        };
        let dual = run.claim(lane, final_bound);
        if lane == Lane::Adaptive {
            run.prove(Some("8"));
        }
        run.finish(TerminationReason::Optimal);
        let result = run.controller.result().unwrap();
        assert_eq!(result.primal_source, Some(lane.into()));
        assert_eq!(result.primal_trust, Some(TrustLevel::MiplibVerified));
        assert_eq!(result.dual_trust, Some(trust));
        assert_eq!(
            result.termination.supporting_claims,
            if lane == Lane::Adaptive {
                vec![primal]
            } else {
                vec![primal, dual]
            }
        );
    }
}

#[test]
fn combines_claims_in_both_directions() {
    let mut run = Run::min();
    run.primal(Lane::Adaptive, 9.0);
    run.claim(Lane::Baseline, solved_bound(9.0));
    run.finish(TerminationReason::Optimal);
    let result = run.controller.result().unwrap();
    assert_eq!(result.primal_source, Some(Lane::Adaptive.into()));
    assert_eq!(result.dual_source, Some(Lane::Baseline.into()));
    let mut run = Run::min();
    run.primal(Lane::Baseline, 9.0);
    run.claim(Lane::Adaptive, agent_bound(9.0));
    run.prove(Some("9"));
    run.finish(TerminationReason::Optimal);
    assert_eq!(
        run.controller.result().unwrap().termination.trust,
        Some(TrustLevel::VeriftAccepted)
    );
}

#[test]
fn objective_direction_and_central_gap_are_consistent() {
    let mut run = Run::new(ObjectiveSense::Maximize, 0.02);
    run.primal(Lane::Baseline, 99.0);
    run.claim(Lane::Baseline, solved_bound(104.0));
    run.primal(Lane::Adaptive, 100.0);
    run.claim(Lane::Adaptive, agent_bound(102.0));
    run.prove(Some("102"));
    run.finish(TerminationReason::GapLimit);
    let result = run.controller.result().unwrap();
    assert_eq!(result.objective_sense, ObjectiveSense::Maximize);
    assert_eq!(result.primal_bound, Some(number(100.0)));
    assert_eq!(result.dual_bound, Some(number(102.0)));
    assert_eq!(result.relative_gap, Some(number(0.02)));
}

#[test]
fn adaptive_mathematical_claims_require_evidence_and_leave_optimality_to_the_controller() {
    let mut run = Run::min();
    let solution = run.primal(Lane::Adaptive, 8.0);
    for claim in [
        solved_bound(8.0),
        Claim::Infeasible { evidence: None },
        Claim::Unbounded { evidence: None },
        Claim::Optimal {
            solution,
            bound: number(8.0),
            evidence: Some(evidence()),
        },
    ] {
        let id = run.claim(Lane::Adaptive, claim);
        assert_eq!(
            run.controller.claim(id).unwrap().disposition,
            ClaimDisposition::Rejected
        );
        assert!(run.controller.snapshot().provisional.is_none());
    }
    run.claim(Lane::Adaptive, agent_bound(8.0));
    run.prove(Some("8"));
    run.finish(TerminationReason::Optimal);
}

#[test]
fn agent_unbounded_needs_native_confirmation() {
    let mut run = Run::min();
    let claim = run.claim(
        Lane::Adaptive,
        Claim::Unbounded {
            evidence: Some(evidence()),
        },
    );
    assert_eq!(
        run.controller.claim(claim).unwrap().trust,
        TrustLevel::AgentReported
    );
    assert!(!run.controller.can_commit());
    run.event(Event::BaselineStatusReported {
        native_status: "INF_OR_UNBD".into(),
    });
    assert!(!run.controller.can_commit());
    let native = run.claim(Lane::Baseline, Claim::Unbounded { evidence: None });
    run.finish(TerminationReason::Unbounded);
    assert_eq!(
        run.controller
            .result()
            .unwrap()
            .termination
            .supporting_claims,
        [native]
    );
}

#[test]
fn baseline_claims_refute_agent_unboundedness_in_either_arrival_order() {
    for baseline in [solved_bound(8.0), Claim::Infeasible { evidence: None }] {
        for baseline_first in [true, false] {
            let mut run = Run::min();
            let unbounded = Claim::Unbounded {
                evidence: Some(evidence()),
            };
            let (agent_id, baseline_id) = if baseline_first {
                let id = run.claim(Lane::Baseline, baseline.clone());
                (run.claim(Lane::Adaptive, unbounded), id)
            } else {
                let id = run.claim(Lane::Adaptive, unbounded);
                (id, run.claim(Lane::Baseline, baseline.clone()))
            };
            assert_eq!(
                run.controller.claim(agent_id).unwrap().disposition,
                ClaimDisposition::Revoked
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
    assert_eq!(
        run.controller.claim(weak).unwrap().disposition,
        ClaimDisposition::Accepted
    );
    assert_eq!(
        run.controller.claim(bad).unwrap().disposition,
        ClaimDisposition::Revoked
    );
    assert_eq!(
        run.controller.claim(primal).unwrap().disposition,
        ClaimDisposition::Accepted
    );
    assert_eq!(
        run.controller.snapshot().effective.dual.unwrap().value,
        number(90.0)
    );
    let effects = &run.journal.last().unwrap().1;
    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::NotifyAdaptive { feedback }
            if feedback.kind == FeedbackKind::BoundConflict
                && feedback.revoked_claims == [bad]
                && feedback.current_primal == Some(number(100.0))
                && feedback.current_dual == Some(number(90.0))
    )));
    assert!(!run.controller.can_commit());
}

#[test]
fn pending_solution_can_refute_infeasible_before_commit() {
    let mut run = Run::min();
    let (_, verification) = run.pending_primal(Lane::Baseline, 100.0);
    let infeasible = run.claim(
        Lane::Adaptive,
        Claim::Infeasible {
            evidence: Some(evidence()),
        },
    );
    assert!(run.controller.snapshot().proof.goal.is_some());
    assert!(run.controller.snapshot().provisional.is_none());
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
            evidence: None,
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
    for contradiction in [solved_bound(101.0), Claim::Infeasible { evidence: None }] {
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
    assert!(run.controller.snapshot().proof.goal.is_some());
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
            evidence: None,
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
        run.claim(
            winner,
            Claim::Infeasible {
                evidence: (winner == Lane::Adaptive).then(evidence),
            },
        );
        if winner == Lane::Adaptive {
            run.prove(None);
        }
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
    let late = run.claim(
        Lane::Adaptive,
        Claim::Infeasible {
            evidence: Some(evidence()),
        },
    );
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
                1 | 2 => { run.claim(lane, Claim::DualBound { value: number(f64::from(value)), evidence: (lane == Lane::Adaptive).then(evidence) }); }
                3 => { run.claim(lane, Claim::Infeasible { evidence: (lane == Lane::Adaptive).then(evidence) }); }
                4 => {
                    let target = run.controller.claims().filter(|c| c.source == Lane::Adaptive)
                        .map(|c| c.id).last();
                    if let Some(claim_id) = target {
                        run.claim(Lane::Adaptive, Claim::Retract { claim_id });
                    }
                }
                5 => {
                    let (id, verification) = run.pending_primal(lane, f64::from(value));
                    run.claim(lane, Claim::Optimal { solution: id, bound: number(f64::from(value)), evidence: None });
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
fn frozen_threshold_survives_refuted_report_and_uses_latest_solution() {
    let mut run = Run::new(ObjectiveSense::Minimize, 0.0001);
    let trigger = run.claim(Lane::Adaptive, agent_bound(1000.0));
    assert!(run.controller.snapshot().proof.goal.is_none());
    let anchor = run.primal(Lane::Adaptive, 1000.0);
    let goal = run.controller.snapshot().proof.goal.clone().unwrap();
    assert_eq!(
        (goal.trigger, goal.anchor, goal.requested.as_deref()),
        (trigger, Some(anchor), Some("9999/10"))
    );
    let a = run.attempt();
    let new_p = run.primal(Lane::Baseline, 999.95);
    assert_eq!(
        run.controller.claim(trigger).unwrap().disposition,
        ClaimDisposition::Revoked
    );
    assert_eq!(run.controller.snapshot().proof.goal.as_ref(), Some(&goal));
    assert!(!run.controller.can_commit());
    run.checked(a, Some("9999/10"));
    run.finish(TerminationReason::GapLimit);
    let result = run.controller.result().unwrap();
    assert_eq!(result.termination.supporting_claims, [new_p]);
    assert_eq!(result.exact.gap.as_deref(), Some("1/19999"));
    assert_eq!(result.dual_source, Some(rift_core::state::Source::Verift));
    assert_eq!(
        serde_json::from_slice::<rift_core::result::SolveResult>(
            &serde_json::to_vec(&result).unwrap()
        )
        .unwrap(),
        result
    );
}

#[test]
fn duplicate_bound_values_are_distinct_reports_but_one_goal() {
    let mut run = Run::min();
    run.primal(Lane::Baseline, 10.0);
    for s in ["1e1", "10.000", "9.5"] {
        run.event(Event::BoundReported {
            value: s.into(),
            evidence: evidence(),
        });
    }
    let effects: Vec<_> = run
        .journal
        .iter()
        .flat_map(|(_, effects)| effects.iter())
        .collect();
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(e, Effect::ProofGoalIssued { .. }))
            .count(),
        1
    );
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(e, Effect::BoundSubmitted { .. }))
            .count(),
        3
    );
    assert!(!run.controller.can_commit());
}

#[test]
fn stronger_integer_transfer_has_no_rounding_on_the_request() {
    let mut run = Run::new(ObjectiveSense::Minimize, 0.0001);
    run.primal(Lane::Adaptive, 1471.);
    run.claim(Lane::Adaptive, agent_bound(1471.));
    assert_eq!(
        run.controller.snapshot().proof.requested.as_deref(),
        Some("14708529/10000")
    );
    run.prove(Some("1470"));
    run.prove(Some("1471"));
    run.finish(TerminationReason::Optimal);
    let result = run.controller.result().unwrap();
    assert_eq!(result.exact.dual.as_deref(), Some("1471"));
    assert_eq!(result.exact.gap.as_deref(), Some("0"));
}

#[test]
fn signed_exact_goals_and_zero_do_not_use_negative_gaps() {
    use ObjectiveSense::*;
    for (sense, p, gap, request) in [
        (Minimize, -1000., 1e-4, "-10001/10"),
        (Maximize, -1000., 1e-4, "-9999/10"),
        (Maximize, 1000., 1e-4, "10001/10"),
        (Minimize, 0., 2., "0"),
        (Maximize, 0., 1e-4, "0"),
        (Maximize, 17., 0., "17"),
    ] {
        let mut run = Run::new(sense, gap);
        run.primal(Lane::Adaptive, p);
        run.claim(Lane::Adaptive, agent_bound(p));
        assert_eq!(
            run.controller.snapshot().proof.requested.as_deref(),
            Some(request)
        );
        run.prove(Some(request));
        run.finish(if p == 0. || gap == 0. {
            TerminationReason::Optimal
        } else {
            TerminationReason::GapLimit
        });
    }
}

#[test]
fn large_gap_rechecks_a_fixed_goal_across_zero() {
    for improved in [10., -5.] {
        let mut run = Run::new(ObjectiveSense::Minimize, 2.);
        run.primal(Lane::Baseline, 100.);
        run.claim(Lane::Adaptive, agent_bound(-100.));
        let goal = run.controller.snapshot().proof.goal.clone();
        run.primal(Lane::Adaptive, improved);
        run.prove(Some("-100"));
        assert!(!run.controller.can_commit());
        assert_eq!(run.controller.snapshot().proof.goal, goal);
        run.prove(Some("-10"));
        run.finish(TerminationReason::GapLimit);
    }
}

#[test]
fn baseline_closes_a_live_goal_without_waiting_for_proof() {
    for (sense, sign) in [
        (ObjectiveSense::Minimize, 1.),
        (ObjectiveSense::Maximize, -1.),
    ] {
        for dual in [99., 99.5, 100.] {
            let mut run = Run::new(sense, 0.01);
            run.event(Event::ProofStarted { independent: false });
            let p = run.primal(Lane::Adaptive, sign * 100.);
            run.claim(Lane::Adaptive, agent_bound(sign * 100.));
            let _pending = run.attempt();
            run.claim(Lane::Baseline, solved_bound(sign * 98.));
            assert!(!run.controller.can_commit());
            let d = run.claim(Lane::Baseline, solved_bound(sign * dual));
            run.finish(if dual == 100. {
                TerminationReason::Optimal
            } else {
                TerminationReason::GapLimit
            });
            let r = run.controller.result().unwrap();
            assert_eq!(r.termination.supporting_claims, [p, d]);
            assert_eq!(r.proof.status, rift_core::proof::ProofStatus::NotRequired);
        }
    }
}

#[test]
fn baseline_wins_review_even_with_a_stronger_progress_dual() {
    let mut run = Run::new(ObjectiveSense::Minimize, 0.0001);
    let p = run.primal(Lane::Adaptive, 1000.);
    run.claim(Lane::Adaptive, agent_bound(1000.));
    run.prove(Some("1000"));
    let d = run.claim(Lane::Baseline, solved_bound(999.95));
    run.finish(TerminationReason::GapLimit);
    let r = run.controller.result().unwrap();
    assert_eq!(r.termination.supporting_claims, [p, d]);
    assert_eq!(r.exact.gap.as_deref(), Some("1/20000"));
    assert_eq!(r.dual_trust, Some(TrustLevel::SolverReported));
    assert_eq!(r.proof.status, rift_core::proof::ProofStatus::NotRequired);
    assert!(r.proof.evidence.is_none());
}

#[test]
fn contradictory_verified_bound_never_gets_clamped() {
    let mut run = Run::new(ObjectiveSense::Minimize, 0.0001);
    run.primal(Lane::Baseline, 1000.);
    run.claim(Lane::Adaptive, agent_bound(1000.));
    let a = run.attempt();
    run.primal(Lane::Adaptive, 999.95);
    run.claim(Lane::Baseline, solved_bound(999.95));
    run.checked(a, Some("1000"));
    run.finish(TerminationReason::Inconsistent);
    let r = run.controller.result().unwrap();
    assert_eq!(r.dual_bound, None);
    assert_eq!(r.proof.evidence.unwrap().proved.as_deref(), Some("1000"));
}

#[test]
fn retraction_and_conversation_exit_do_not_cancel_an_attempt() {
    let mut run = Run::min();
    run.primal(Lane::Baseline, 20.);
    let id = run.claim(Lane::Adaptive, agent_bound(20.));
    let a = run.attempt();
    run.claim(Lane::Adaptive, Claim::Retract { claim_id: id });
    run.event(Event::AdaptiveFinished {
        request_id: "finish".into(),
    });
    run.exit(Lane::Adaptive, LaneExitKind::Completed);
    run.exit(Lane::Baseline, LaneExitKind::Completed);
    run.event(Event::ProofExited { detail: None });
    assert!(!run.controller.can_commit());
    run.checked(a, Some("20"));
    run.finish(TerminationReason::Optimal);
}

#[test]
fn direct_bound_closes_with_a_later_incumbent_in_either_direction() {
    for (sense, sign, request) in [
        (ObjectiveSense::Minimize, 1., "99"),
        (ObjectiveSense::Maximize, -1., "-99"),
    ] {
        let mut run = Run::new(sense, 0.01);
        let a = run.direct(Some(request));
        run.checked(a.clone(), Some(request));
        let weaker = run.direct(Some("0"));
        run.checked(weaker, Some("0"));
        assert!(!run.controller.can_commit());
        assert_eq!(
            run.controller.snapshot().effective.dual.unwrap().value,
            number(sign * 99.)
        );
        run.primal(Lane::Baseline, sign * 100.);
        run.finish(TerminationReason::GapLimit);
        let result = run.controller.result().unwrap();
        assert_eq!(result.proof.goal.unwrap().id, a.goal);
        assert_eq!(result.proof.evidence.unwrap().attempt, a);
        assert_eq!(result.exact.gap.as_deref(), Some("1/100"));
    }
}

#[test]
fn direct_infeasibility_requires_matching_formal_evidence_and_survives_solver_exit() {
    let mut run = Run::min();
    run.event(Event::ProofStarted { independent: true });
    run.exit(Lane::Adaptive, LaneExitKind::Completed);
    run.exit(Lane::Baseline, LaneExitKind::Completed);
    assert!(!run.controller.can_commit());
    let a = run.direct(None);
    run.checked(a, Some("123"));
    assert!(!run.controller.can_commit());
    let b = run.direct(None);
    run.event(Event::ProofExited { detail: None });
    assert!(!run.controller.can_commit());
    run.checked(b, None);
    run.finish(TerminationReason::Infeasible);
}

#[test]
fn independent_attempt_survives_invalidation_of_an_adaptive_goal() {
    let mut run = Run::min();
    run.primal(Lane::Baseline, 20.);
    run.claim(Lane::Adaptive, agent_bound(20.));
    let named = run.attempt();
    let direct = run.direct(Some("18"));
    run.primal(Lane::Adaptive, 18.);
    assert!(!run.controller.attempt_pending(&named.id));
    assert!(run.controller.attempt_pending(&direct.id));
    run.checked(named, Some("20"));
    let mut wrong = direct.clone();
    wrong.snapshot = ArtifactId::of(b"another snapshot");
    run.checked(wrong, Some("18"));
    assert!(!run.controller.can_commit());
    run.checked(direct, Some("18"));
    run.finish(TerminationReason::Optimal);
}

#[test]
fn legacy_goal_dependent_agent_does_not_delay_exhaustion() {
    let mut run = Run::min();
    run.event(Event::ProofStarted { independent: false });
    run.exit(Lane::Adaptive, LaneExitKind::Completed);
    run.exit(Lane::Baseline, LaneExitKind::Completed);
    run.finish(TerminationReason::Exhausted);
}

#[test]
fn rejected_attempt_is_not_a_refutation_or_a_retry_of_adaptive() {
    let mut run = Run::min();
    run.event(Event::ProofStarted { independent: false });
    let id = run.claim(
        Lane::Adaptive,
        Claim::Infeasible {
            evidence: Some(evidence()),
        },
    );
    run.exit(Lane::Adaptive, LaneExitKind::Completed);
    run.exit(Lane::Baseline, LaneExitKind::Failed);
    let a = run.attempt();
    run.event(Event::ProofChecked {
        attempt: a.clone(),
        receipt: None,
        diagnostic: Some("bad proof".into()),
    });
    run.checked(a, None);
    assert_eq!(
        run.controller.claim(id).unwrap().disposition,
        ClaimDisposition::Accepted
    );
    run.prove(Some("1000000"));
    run.prove(None);
    run.finish(TerminationReason::Infeasible);
    assert!(run.controller.result().unwrap().dual_bound.is_none());
}

#[test]
fn refuted_goal_does_not_adopt_late_completions() {
    let mut run = Run::min();
    run.primal(Lane::Adaptive, 20.);
    run.claim(Lane::Adaptive, agent_bound(20.));
    let a = run.attempt();
    run.primal(Lane::Baseline, 18.);
    assert!(run.controller.snapshot().proof.goal.is_none());
    run.claim(Lane::Adaptive, agent_bound(18.));
    let b = run.attempt();
    assert!(b.goal > a.goal);
    run.checked(a, Some("20"));
    let mut wrong = b.clone();
    wrong.snapshot = ArtifactId::of(b"different");
    run.checked(wrong, Some("18"));
    assert!(!run.controller.can_commit());
    run.checked(b, Some("18"));
    run.finish(TerminationReason::Optimal);
}

#[test]
fn worker_completion_uses_a_half_open_window() {
    for t in [999, 1000, 1001] {
        let mut run = Run::min();
        run.primal(Lane::Adaptive, 20.);
        run.claim(Lane::Adaptive, agent_bound(20.));
        let a = run.attempt();
        run.elapsed = t;
        run.checked(a, Some("20"));
        run.finish(if t == 999 {
            TerminationReason::Optimal
        } else {
            TerminationReason::TimeLimit
        });
        if t >= 1000 {
            let r = run.controller.result().unwrap();
            assert!(r.dual_bound.is_none());
            assert_eq!(r.proof.status, rift_core::proof::ProofStatus::NotVerified);
        }
    }
}

#[test]
fn unresolved_witness_at_deadline_prevents_a_success() {
    let mut run = Run::min();
    run.claim(
        Lane::Adaptive,
        Claim::Infeasible {
            evidence: Some(evidence()),
        },
    );
    let _ = run.pending_primal(Lane::Baseline, 10.);
    run.prove(None);
    run.elapsed = 1000;
    run.event(Event::DeadlineReached);
    run.finish(TerminationReason::TimeLimit);
}

#[test]
fn certified_optimum_selects_the_exact_witness_behind_a_roundoff_crossing() {
    for lane in [Lane::Adaptive, Lane::Baseline] {
        let mut run = Run::new(ObjectiveSense::Minimize, 0.0001);
        let strict = run.primal(lane, 4521.);
        let attempt = run.direct(Some("4521"));
        let float = run.floating_primal(Lane::Baseline, 4520.999999999948);
        assert_eq!(
            run.controller
                .snapshot()
                .effective
                .primal
                .unwrap()
                .bound
                .claim_id,
            float
        );
        run.checked(attempt, Some("4521"));
        assert_eq!(
            run.controller
                .snapshot()
                .effective
                .primal
                .unwrap()
                .bound
                .claim_id,
            strict
        );
        run.finish(TerminationReason::Optimal);
        let result = run.controller.result().unwrap();
        assert_eq!(result.termination.supporting_claims, [strict]);
        assert_eq!(
            result.solution_hash,
            Some(ArtifactId::of(&4521f64.to_le_bytes()))
        );
        assert!(result.exact.strict_primal);
        assert_eq!(result.exact.primal.as_deref(), Some("4521"));
        assert_eq!(result.exact.primal, result.exact.dual);
        assert_eq!(result.exact.gap.as_deref(), Some("0"));
    }
}

#[test]
fn cancellation_before_commit_keeps_the_search_incumbent() {
    let mut run = Run::min();
    run.primal(Lane::Adaptive, 4521.);
    let a = run.direct(Some("4521"));
    let value = 4520.999999999948_f64;
    run.floating_primal(Lane::Baseline, value);
    run.checked(a, Some("4521"));
    assert!(run.controller.can_commit());
    run.event(Event::CancellationRequested);
    run.finish(TerminationReason::Cancelled);
    let result = run.controller.result().unwrap();
    assert_eq!(
        result.solution_hash,
        Some(ArtifactId::of(&value.to_le_bytes()))
    );
    assert!(!result.exact.strict_primal);
}

#[test]
fn only_a_small_floating_crossing_closes_without_altering_the_proved_bound() {
    for (sense, sign) in [
        (ObjectiveSense::Minimize, 1.),
        (ObjectiveSense::Maximize, -1.),
    ] {
        let bound = (20. * sign).to_string();
        let mut run = Run::new(sense, 0.);
        let a = run.direct(Some(&bound));
        run.checked(a, Some(&bound));
        run.floating_primal(Lane::Baseline, sign * (20. + 1e-9));
        assert!(!run.controller.can_commit(), "a positive gap stays open");
        run.floating_primal(Lane::Baseline, sign * (20. - 1e-9));
        assert_eq!(
            run.controller.snapshot().effective.gap,
            Gap::Finite(Finite::ZERO)
        );
        run.finish(TerminationReason::Optimal);
        let result = run.controller.result().unwrap();
        assert!(!result.exact.strict_primal);
        assert_ne!(result.exact.primal, result.exact.dual);
        assert_eq!(result.exact.dual, Some(bound.clone()));
        assert_eq!(result.exact.gap.as_deref(), Some("0"));

        let mut conflict = Run::new(sense, 0.);
        conflict.primal(Lane::Adaptive, sign * (20. - 1e-9));
        let a = conflict.direct(Some(&bound));
        conflict.checked(a, Some(&bound));
        conflict.finish(TerminationReason::Inconsistent);
    }
}

#[test]
fn tolerance_crossing_alone_is_not_an_exact_refutation() {
    let mut run = Run::min();
    run.primal(Lane::Baseline, 20.);
    run.claim(Lane::Adaptive, agent_bound(20.));
    let a = run.attempt();
    run.floating_primal(Lane::Adaptive, 19.);
    let effects = &run.journal.last().unwrap().1;
    assert!(!effects.iter().any(|e| matches!(
        e,
        Effect::ClaimRefuted { .. } | Effect::ProofGoalInvalidated { .. }
    )));
    run.checked(a, Some("20"));
    assert!(!run.controller.can_commit());
    run.primal(Lane::Baseline, 19.5);
    run.finish(TerminationReason::Inconsistent);
}

#[test]
fn witness_can_only_target_an_active_adaptive_global_report() {
    let mut run = Run::min();
    let b = run.claim(Lane::Baseline, solved_bound(5.));
    for claim_id in [b, ClaimId(99)] {
        let effects = run.event(Event::RefutationSubmitted {
            claim_id,
            solution: evidence(),
        });
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, Effect::VerifySolution { .. }))
        );
    }
    let weak = run.claim(Lane::Adaptive, agent_bound(9.));
    let strong = run.claim(Lane::Adaptive, agent_bound(10.));
    run.event(Event::AdaptiveFinished {
        request_id: "done".into(),
    });
    let later = run.claim(Lane::Adaptive, agent_bound(30.));
    assert_eq!(
        run.controller.claim(later).unwrap().disposition,
        ClaimDisposition::Rejected
    );
    let artifact = ArtifactId::of(b"witness");
    run.event(Event::RefutationSubmitted {
        claim_id: strong,
        solution: artifact,
    });
    let id = ClaimId(run.controller.snapshot().last_event.0);
    let effects = run.event(Event::SolutionVerified {
        claim_id: id,
        submitted_artifact: artifact,
        result: VerificationResult::Checked {
            strict: true,
            exact_objective: "19/2".into(),
            solution: VerifiedSolution {
                model_id: run.config.model_id,
                artifact_id: artifact,
                quality: SolutionQuality {
                    objective: number(9.5),
                    max_bound_violation: Finite::ZERO,
                    max_row_violation: Finite::ZERO,
                    max_integrality_violation: Finite::ZERO,
                },
            },
        },
    });
    assert!(effects.iter().any(
        |e| matches!(e,Effect::ClaimRefuted{claim_id,witness} if *claim_id==strong && *witness==id)
    ));
    assert_eq!(
        run.controller.claim(weak).unwrap().disposition,
        ClaimDisposition::Accepted
    );
    run.claim(Lane::Baseline, solved_bound(9.5));
    run.finish(TerminationReason::Optimal);
    assert_eq!(
        run.controller.result().unwrap().primal_source,
        Some(rift_core::state::Source::Witness)
    );
}

#[test]
fn candidate_fit_uses_the_exact_controller_threshold_and_crossing_policy() {
    for (sense, sign) in [
        (ObjectiveSense::Minimize, 1.),
        (ObjectiveSense::Maximize, -1.),
    ] {
        let mut run = Run::new(sense, 0.0001);
        let eval = |run: &Run, value: f64| {
            run.controller
                .snapshot()
                .assess_proof(Some(&(value * sign).to_string()))
        };
        assert!(eval(&run, 329900.).is_none());
        let p = sign * 326481.1428279898;
        run.floating_primal(Lane::Adaptive, p);
        run.claim(Lane::Adaptive, agent_bound(p));
        let candidate = eval(&run, 326481.).unwrap();
        assert_eq!(candidate.meets_goal, Some(true));
        assert!(candidate.would_close && !candidate.conflict);
        assert!(eval(&run, 329900.).unwrap().conflict);
        assert!(
            run.controller
                .snapshot()
                .assess_proof(None)
                .unwrap()
                .conflict
        );
        assert!(!eval(&run, 326448.).unwrap().would_close);
        let at_limit = run
            .controller
            .snapshot()
            .assess_proof(Some(&candidate.required))
            .unwrap();
        assert!(at_limit.would_close && at_limit.meets_goal == Some(true));
        assert!(eval(&run, 326481.142827991).unwrap().would_close);
        assert!(run.controller.snapshot().proof.evidence.is_none());
        assert!(!run.controller.can_commit());
        let bound = (326481. * sign).to_string();
        let attempt = run.direct(Some(&bound));
        run.checked(attempt, Some(&bound));
        run.finish(TerminationReason::GapLimit);
    }
    let mut run = Run::min();
    run.primal(Lane::Baseline, 20.);
    assert!(
        run.controller
            .snapshot()
            .assess_proof(Some("20.000000000000000001"))
            .unwrap()
            .conflict
    );
}
