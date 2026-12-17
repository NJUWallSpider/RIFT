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
        formal: None,
        value: number(value),
        evidence: None,
    }
}

fn evidence() -> ArtifactId {
    ArtifactId::of(b"test evidence")
}

fn agent_bound(value: f64) -> Claim {
    Claim::DualBound {
        formal: None,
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
        let effects = self.event(Event::ClaimReceived { lane, claim });
        let id = ClaimId(self.controller.snapshot().last_event.0);
        for effect in effects {
            if let Effect::VerifyProof { goal } = effect {
                self.event(Event::ProofVerified {
                    goal,
                    result: Ok(rift_core::controller::ProofReceipt {
                        path: rift_core::controller::ProofPath::Kernel,
                        detail: "test worker".into(),
                    }),
                });
            }
        }
        id
    }

    fn pending_primal(&mut self, lane: Lane, value: f64) -> (ClaimId, Event) {
        let artifact = ArtifactId::of(&value.to_le_bytes());
        let id = self.claim(lane, Claim::PrimalSolution { solution: artifact });
        let result = VerificationResult::Accepted {
            exact_objective: Some(value.to_string()),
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

    fn floating(&mut self, lane: Lane, value: f64) -> ClaimId {
        let (id, mut event) = self.pending_primal(lane, value);
        let Event::SolutionVerified {
            result: VerificationResult::Accepted { strict, .. },
            ..
        } = &mut event
        else {
            unreachable!()
        };
        *strict = false;
        self.event(event);
        id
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
        (Lane::Adaptive, TrustLevel::Kernel),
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
        Some(TrustLevel::Kernel)
    );
}

#[test]
fn objective_direction_and_central_gap_are_consistent() {
    let mut run = Run::new(ObjectiveSense::Maximize, 0.02);
    run.primal(Lane::Baseline, 99.0);
    run.claim(Lane::Baseline, solved_bound(104.0));
    run.primal(Lane::Adaptive, 100.0);
    run.claim(Lane::Adaptive, agent_bound(102.0));
    run.finish(TerminationReason::GapLimit);
    let result = run.controller.result().unwrap();
    assert_eq!(result.objective_sense, ObjectiveSense::Maximize);
    assert_eq!(result.primal_bound, Some(number(100.0)));
    assert_eq!(result.dual_bound, Some(number(102.0)));
    assert_eq!(result.relative_gap, Some(number(0.02)));
}

#[test]
fn only_a_checked_primal_and_a_closing_candidate_issue_a_numeric_target() {
    use rift_core::controller::ProofKind;
    for (sense, p, d, expected) in [
        (ObjectiveSense::Minimize, 1000., 999.9, "999.9"),
        (ObjectiveSense::Maximize, 1000., 1000.1, "1000.1"),
        (ObjectiveSense::Minimize, -1000., -1000.1, "-1000.1"),
        (ObjectiveSense::Maximize, -1000., -999.9, "-999.9"),
        (ObjectiveSense::Maximize, 0., 0., "0"),
    ] {
        let mut run = Run::new(sense, 0.0001);
        let trigger = run.claim(Lane::Adaptive, solved_bound(d));
        let (anchor, verified) = run.pending_primal(Lane::Baseline, p);
        assert!(run.controller.snapshot().proof_target.is_none());
        run.event(verified);
        let t = run.controller.snapshot().proof_target.clone().unwrap();
        assert_eq!((t.trigger, t.anchor), (trigger, Some(anchor)));
        let ProofKind::Bound(f) = &t.kind else {
            panic!()
        };
        assert_eq!(f.decimal, expected);
        run.claim(Lane::Adaptive, solved_bound(p));
        assert_eq!(
            run.journal
                .iter()
                .flat_map(|(_, e)| e)
                .filter(|e| matches!(e, Effect::ProofGoalIssued { .. }))
                .count(),
            1
        );
        assert!(run.controller.snapshot().effective.dual.is_none());
        assert!(!run.controller.can_commit());
        run.claim(
            Lane::Adaptive,
            Claim::Proof {
                target: t.id,
                evidence: evidence(),
            },
        );
        run.finish(if p == 0. {
            TerminationReason::Optimal
        } else {
            TerminationReason::GapLimit
        });
    }
}

#[test]
fn target_survives_a_refuted_trigger_but_not_a_refuted_threshold() {
    let mut run = Run::new(ObjectiveSense::Minimize, 0.0001);
    run.primal(Lane::Adaptive, 1000.);
    run.claim(Lane::Adaptive, solved_bound(999.89));
    assert!(run.controller.snapshot().proof_target.is_none());
    let trigger = run.claim(Lane::Adaptive, solved_bound(1000.));
    let t = run.controller.snapshot().proof_target.clone().unwrap();
    run.primal(Lane::Baseline, 999.95);
    assert_eq!(
        run.controller.claim(trigger).unwrap().disposition,
        ClaimDisposition::Revoked
    );
    assert_eq!(run.controller.snapshot().proof_target, Some(t.clone()));
    let running = issue(
        &mut run,
        Claim::Proof {
            target: t.id,
            evidence: evidence(),
        },
    );
    run.primal(Lane::Baseline, 999.);
    assert!(run.controller.snapshot().proof_target.is_none());
    run.event(Event::ProofVerified {
        goal: running,
        result: Ok(rift_core::controller::ProofReceipt {
            path: rift_core::controller::ProofPath::Kernel,
            detail: "late".into(),
        }),
    });
    assert!(run.controller.snapshot().effective.dual.is_none());
    let stale = run.claim(
        Lane::Adaptive,
        Claim::Proof {
            target: t.id,
            evidence: evidence(),
        },
    );
    assert_eq!(
        run.controller.claim(stale).unwrap().disposition,
        ClaimDisposition::Rejected
    );
    assert!(!run.controller.can_commit());
}

#[test]
fn rounding_an_exact_threshold_to_the_primal_does_not_prove_optimality() {
    let mut run = Run::new(ObjectiveSense::Minimize, 1e-20);
    run.primal(Lane::Baseline, 1.);
    run.claim(Lane::Adaptive, solved_bound(1.));
    let target = run.controller.snapshot().proof_target.as_ref().unwrap().id;
    run.claim(
        Lane::Adaptive,
        Claim::Proof {
            target,
            evidence: evidence(),
        },
    );
    assert_eq!(
        run.controller.snapshot().effective.gap.finite(),
        Some(number(1e-20))
    );
    run.finish(TerminationReason::GapLimit);
}

#[test]
fn crossing_tolerance_is_one_sided_and_never_overrides_strict_refutation() {
    for (sense, sign) in [
        (ObjectiveSense::Minimize, 1.),
        (ObjectiveSense::Maximize, -1.),
    ] {
        for (p, over, too_far) in [(20., 1e-9, 1e-6), (1e12, 0.005, 0.02)] {
            let mut run = Run::new(sense, 0.);
            run.floating(Lane::Baseline, sign * p);
            run.claim(Lane::Adaptive, solved_bound(sign * (p - over)));
            assert!(
                run.controller.snapshot().proof_target.is_none(),
                "positive gap"
            );
            let bad = run.claim(Lane::Adaptive, solved_bound(sign * (p + too_far)));
            assert_eq!(
                run.controller.claim(bad).unwrap().disposition,
                ClaimDisposition::Revoked
            );
            assert!(run.controller.snapshot().proof_target.is_none());
            let good = run.claim(Lane::Adaptive, solved_bound(sign * (p + over)));
            assert_eq!(
                run.controller
                    .snapshot()
                    .proof_target
                    .as_ref()
                    .unwrap()
                    .trigger,
                good
            );
            assert_eq!(
                run.controller.claim(good).unwrap().disposition,
                ClaimDisposition::Accepted
            );
            assert!(!run.controller.can_commit());
            let mut strict = Run::new(sense, 0.);
            strict.primal(Lane::Baseline, sign * p);
            strict.claim(Lane::Adaptive, solved_bound(sign * (p + over)));
            assert!(strict.controller.snapshot().proof_target.is_none());
        }
    }
}

#[test]
fn crossing_during_a_proof_preserves_the_threshold_and_selects_a_strict_optimum() {
    for strict in [false, true] {
        for (sense, sign) in [
            (ObjectiveSense::Minimize, 1.),
            (ObjectiveSense::Maximize, -1.),
        ] {
            let mut run = Run::new(sense, 0.);
            let anchor = if strict {
                run.primal(Lane::Baseline, sign * 4521.)
            } else {
                run.floating(Lane::Baseline, sign * 4521.)
            };
            run.claim(Lane::Adaptive, solved_bound(sign * 4521.));
            let target = run.controller.snapshot().proof_target.as_ref().unwrap().id;
            let proof = issue(
                &mut run,
                Claim::Proof {
                    target,
                    evidence: evidence(),
                },
            );
            let other = run.floating(Lane::Baseline, sign * 4520.999999999948);
            assert_eq!(
                run.controller.snapshot().proof_target.as_ref().unwrap().id,
                target
            );
            run.event(Event::ProofVerified {
                goal: proof,
                result: Ok(rift_core::controller::ProofReceipt {
                    path: rift_core::controller::ProofPath::Kernel,
                    detail: "verified".into(),
                }),
            });
            let effective = run.controller.snapshot().effective;
            assert_eq!(effective.gap, Gap::Finite(Finite::ZERO));
            assert_eq!(effective.dual.unwrap().value, number(sign * 4521.));
            assert!(!effective.corrected_dual);
            assert_eq!(
                effective.primal.unwrap().bound.claim_id,
                if strict { anchor } else { other }
            );
            run.finish(TerminationReason::Optimal);
        }
    }
}

#[test]
fn exact_checker_objective_survives_binary64_rounding() {
    let mut run = Run::min();
    let (_, mut event) = run.pending_primal(Lane::Baseline, 1.);
    let Event::SolutionVerified {
        result: VerificationResult::Accepted {
            exact_objective, ..
        },
        ..
    } = &mut event
    else {
        unreachable!()
    };
    *exact_objective = Some("99999999999999999999/100000000000000000000".into());
    run.event(event);
    run.claim(Lane::Adaptive, solved_bound(1.));
    assert!(run.controller.snapshot().proof_target.is_none());
    let text = "0.99999999999999999999";
    run.claim(
        Lane::Adaptive,
        Claim::DualBound {
            value: number(1.),
            formal: Some(rift_core::claim::FormalBound {
                decimal: text.into(),
                optimal: false,
            }),
            evidence: None,
        },
    );
    let t = run.controller.snapshot().proof_target.as_ref().unwrap();
    let rift_core::controller::ProofKind::Bound(f) = &t.kind else {
        panic!()
    };
    assert_eq!(f.decimal, text);
}

#[test]
fn infeasibility_needs_a_proof_and_is_invalidated_by_a_witness() {
    let mut run = Run::min();
    run.claim(Lane::Adaptive, Claim::Infeasible { evidence: None });
    assert!(run.controller.snapshot().proof_target.is_some());
    assert!(!run.controller.can_commit());
    run.primal(Lane::Baseline, 5.);
    assert!(run.controller.snapshot().proof_target.is_none());
    run.claim(Lane::Adaptive, Claim::Unbounded { evidence: None });
    assert!(!run.controller.can_commit());
}

#[test]
fn an_agent_report_can_support_unbounded_termination() {
    let mut run = Run::min();
    let claim = run.claim(
        Lane::Adaptive,
        Claim::Unbounded {
            evidence: Some(evidence()),
        },
    );
    run.finish(TerminationReason::Unbounded);
    let termination = run.controller.result().unwrap().termination;
    assert_eq!(termination.trust, Some(TrustLevel::Kernel));
    assert_eq!(termination.supporting_claims, [claim]);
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
    let infeasible = run.claim(
        Lane::Adaptive,
        Claim::Infeasible {
            evidence: Some(evidence()),
        },
    );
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
    assert!(run.controller.can_commit());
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
                1 | 2 => { run.claim(lane, Claim::DualBound { formal: None, value: number(f64::from(value)), evidence: (lane == Lane::Adaptive).then(evidence) }); }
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

fn issue(run: &mut Run, claim: Claim) -> rift_core::controller::ProofGoal {
    let effects = run.event(Event::ClaimReceived {
        lane: Lane::Adaptive,
        claim,
    });
    effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::VerifyProof { goal } => Some(goal),
            _ => None,
        })
        .expect("controller must request independent verification")
}

#[test]
fn proof_goal_locks_model_direction_artifact_and_exact_decimal() {
    use rift_core::{
        claim::FormalBound,
        controller::{ProofKind, ProofPath, ProofReceipt},
    };
    let mut run = Run::new(ObjectiveSense::Maximize, 0.0);
    let formal = FormalBound {
        decimal: "4.00000000000000000001".into(),
        optimal: true,
    };
    let goal = issue(
        &mut run,
        Claim::DualBound {
            value: number(4.0),
            formal: Some(formal.clone()),
            evidence: Some(evidence()),
        },
    );
    assert_eq!(goal.kind, ProofKind::Bound(formal));
    assert_eq!(goal.sense, ObjectiveSense::Maximize);
    assert_eq!(run.controller.snapshot().pending_verifications, 1);
    assert!(run.controller.snapshot().effective.dual.is_none());
    let verified = |goal| Event::ProofVerified {
        goal,
        result: Ok(ProofReceipt {
            path: ProofPath::Native,
            detail: "checked".into(),
        }),
    };
    for different in [0, 1, 2, 3].map(|i| {
        let mut g = goal.clone();
        match i {
            0 => g.model = ModelId::of(b"wrong"),
            1 => g.evidence = ArtifactId::of(b"other"),
            2 => g.kind = ProofKind::Infeasible,
            _ => g.sense = ObjectiveSense::Minimize,
        }
        g
    }) {
        let event = run.controller.envelope(verified(different), run.elapsed);
        assert!(run.controller.apply(event).is_err());
    }
    run.exit(Lane::Adaptive, LaneExitKind::Completed);
    run.exit(Lane::Baseline, LaneExitKind::Completed);
    assert!(!run.controller.can_commit());
    run.event(verified(goal.clone()));
    assert_eq!(
        run.controller.claim(goal.claim_id).unwrap().trust,
        TrustLevel::Native
    );
    run.finish(TerminationReason::Exhausted);
}

#[test]
fn failed_retracted_and_late_proofs_never_become_bounds() {
    use rift_core::controller::{ProofPath, ProofReceipt};
    let mut run = Run::min();
    let goal = issue(&mut run, agent_bound(1.0));
    run.event(Event::ProofVerified {
        goal: goal.clone(),
        result: Err("wrong theorem".into()),
    });
    assert_eq!(
        run.controller.claim(goal.claim_id).unwrap().disposition,
        ClaimDisposition::Rejected
    );
    let late = |goal| Event::ProofVerified {
        goal,
        result: Ok(ProofReceipt {
            path: ProofPath::Solver,
            detail: "late".into(),
        }),
    };
    run.event(late(goal));
    let next = issue(&mut run, agent_bound(2.0));
    run.claim(
        Lane::Adaptive,
        Claim::Retract {
            claim_id: next.claim_id,
        },
    );
    run.event(late(next));
    let last = issue(&mut run, agent_bound(3.0));
    run.elapsed = 1000;
    run.event(Event::DeadlineReached);
    run.event(late(last));
    assert_eq!(run.controller.snapshot().statistics.accepted_dual_bounds, 0);
    assert!(run.controller.snapshot().effective.dual.is_none());
    run.finish(TerminationReason::TimeLimit);
}

#[test]
fn baseline_does_not_wait_for_an_unrelated_proof() {
    let mut run = Run::min();
    let goal = issue(&mut run, agent_bound(1.0));
    run.claim(Lane::Baseline, Claim::Infeasible { evidence: None });
    run.finish(TerminationReason::Infeasible);
    assert_eq!(
        run.controller.claim(goal.claim_id).unwrap().disposition,
        ClaimDisposition::Rejected
    );
    assert_eq!(run.controller.snapshot().pending_verifications, 0);
}
