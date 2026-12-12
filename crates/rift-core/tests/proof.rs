use rift_core::{
    ArtifactId, ClaimId, ModelId, SessionId,
    bounds::{Finite, Gap, ObjectiveSense},
    claim::{Claim, ClaimDisposition, TrustLevel},
    controller::{Controller, Effect},
    event::{Event, Lane, LaneExit, LaneExitKind},
    miplib::{SolutionQuality, VerificationResult, VerifiedSolution},
    proof::{ProofBinding, ProofClaimKind, ProofMode, ProofResult, ProofSemantics, ProofStatus},
    state::{ControllerConfig, TerminationReason},
};

const TIME_LIMIT: u64 = 1_000;
const PROOF_LIMIT: u64 = 100;

fn number(value: f64) -> Finite {
    value.try_into().unwrap()
}

fn running(mode: ProofMode, objective_sense: ObjectiveSense) -> Controller {
    let mut controller = Controller::new_with_proof(
        SessionId(uuid::Uuid::from_u128(1 << 64)),
        ControllerConfig {
            model_id: ModelId::of(b"proof fixture"),
            objective_sense,
            time_limit_ms: TIME_LIMIT,
            relative_gap_limit: Finite::ZERO,
        },
        mode,
        PROOF_LIMIT,
    )
    .unwrap();
    tick(&mut controller, Event::SessionStarted);
    for lane in [Lane::Baseline, Lane::Adaptive] {
        tick(&mut controller, Event::LaneStarted { lane });
    }
    controller
}

fn apply(controller: &mut Controller, event: Event, elapsed_ms: u64) -> Vec<Effect> {
    let envelope = controller.envelope(event, elapsed_ms);
    controller.apply(envelope).unwrap()
}

fn tick(controller: &mut Controller, event: Event) -> Vec<Effect> {
    let elapsed = controller.snapshot().elapsed_ms + 1;
    apply(controller, event, elapsed)
}

fn submit(controller: &mut Controller, lane: Lane, claim: Claim) -> (ClaimId, Vec<Effect>) {
    let effects = tick(controller, Event::ClaimReceived { lane, claim });
    (ClaimId(controller.snapshot().last_event.0), effects)
}

fn bound(controller: &mut Controller, value: f64) -> ProofBinding {
    let elapsed = controller.snapshot().elapsed_ms + 1;
    bound_at(controller, value, elapsed)
}

fn bound_at(controller: &mut Controller, value: f64, elapsed_ms: u64) -> ProofBinding {
    let evidence = ArtifactId::of(b"bound evidence");
    let effects = apply(
        controller,
        Event::ClaimReceived {
            lane: Lane::Adaptive,
            claim: Claim::DualBound {
                value: number(value),
                evidence: Some(evidence),
            },
        },
        elapsed_ms,
    );
    let id = ClaimId(controller.snapshot().last_event.0);
    let tasks: Vec<_> = effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::CreateProofTask {
                binding,
                evidence: archived,
            } => {
                assert_eq!(evidence, archived);
                Some(binding)
            }
            _ => None,
        })
        .collect();
    let [binding] = tasks.as_slice() else {
        panic!("expected one proof task for {id:?}");
    };
    assert_eq!(binding.claim_id, id);
    *binding
}

fn result(binding: ProofBinding, status: ProofStatus) -> Event {
    let mut result = ProofResult::new(binding, status, None);
    if matches!(status, ProofStatus::Verified | ProofStatus::Disproved) {
        result.target_hash = Some(ArtifactId::of(b"archived target"));
        result.proof_hash = Some(ArtifactId::of(b"archived proof"));
    }
    Event::ProofFinished { result }
}

fn finish(controller: &mut Controller, reason: TerminationReason) -> Vec<Effect> {
    assert!(controller.can_commit());
    let effects = tick(controller, Event::CommitDecision);
    assert!(effects.iter().any(|effect| matches!(
        effect, Effect::BeginFinalization { termination } if termination.reason == reason
    )));
    effects
}

#[test]
fn strict_admits_only_matching_verified_bounds_and_aggregates_in_original_units() {
    let mut controller = running(ProofMode::Strict, ObjectiveSense::Maximize);
    let weaker = bound(&mut controller, 11.0);
    let tighter = bound(&mut controller, 8.0);
    let snapshot = controller.snapshot();
    assert_eq!(tighter.session_id, snapshot.session_id);
    assert_eq!(tighter.model_hash, snapshot.model_id);
    assert_eq!(tighter.canonical_bound, number(-8.0));
    assert_eq!(tighter.objective_sense, ObjectiveSense::Maximize);
    assert_eq!(tighter.claim_kind, ProofClaimKind::DualBound);
    assert_eq!(tighter.semantics, ProofSemantics::ExactMps);
    assert_eq!(tighter.deadline, snapshot.elapsed_ms + PROOF_LIMIT);
    assert_ne!(weaker.task_id, tighter.task_id);
    let claim = controller.claim(tighter.claim_id).unwrap();
    assert_eq!(claim.disposition, ClaimDisposition::Pending);
    assert_eq!(claim.proof_status, Some(ProofStatus::Pending));
    assert!(controller.snapshot().effective.dual.is_none());

    let mut wrong_model = tighter;
    wrong_model.model_hash = ModelId::of(b"other instance");
    let mut wrong_session = tighter;
    wrong_session.session_id = SessionId(uuid::Uuid::from_u128(2 << 64));
    let mut wrong_bound = tighter;
    wrong_bound.canonical_bound = number(-9.0);
    for wrong in [wrong_model, wrong_session, wrong_bound] {
        tick(&mut controller, result(wrong, ProofStatus::Verified));
        assert!(controller.snapshot().effective.dual.is_none());
    }

    let effects = tick(&mut controller, result(tighter, ProofStatus::Verified));
    assert!(effects.contains(&Effect::ProofStatusChanged {
        claim_id: tighter.claim_id,
        status: ProofStatus::Verified,
    }));
    assert!(effects.contains(&Effect::ClaimChanged {
        claim_id: tighter.claim_id,
        disposition: ClaimDisposition::Accepted,
        verification_error: None,
    }));
    let dual = controller.snapshot().effective.dual.unwrap();
    assert_eq!(dual.value, number(8.0));
    assert_eq!(dual.trust, TrustLevel::LeanVerified);
    tick(&mut controller, result(weaker, ProofStatus::Verified));
    tick(&mut controller, result(tighter, ProofStatus::Disproved));
    assert_eq!(controller.snapshot().effective.dual, Some(dual));
    assert_eq!(controller.snapshot().statistics.accepted_dual_bounds, 2);

    submit(
        &mut controller,
        Lane::Adaptive,
        Claim::Retract {
            claim_id: tighter.claim_id,
        },
    );
    assert_eq!(
        controller.snapshot().effective.dual.unwrap().claim_id,
        weaker.claim_id
    );
}

#[test]
fn shadow_preserves_adaptive_trust_for_all_proof_verdicts() {
    for status in [
        ProofStatus::Verified,
        ProofStatus::Disproved,
        ProofStatus::Unknown,
    ] {
        let mut controller = running(ProofMode::Shadow, ObjectiveSense::Minimize);
        let task = bound(&mut controller, 2.0);
        let before = controller.snapshot().effective.dual.unwrap();
        assert_eq!(before.trust, TrustLevel::AgentReported);
        assert_eq!(before.value, number(2.0));
        tick(&mut controller, result(task, status));
        assert_eq!(controller.snapshot().effective.dual, Some(before));
        let claim = controller.claim(task.claim_id).unwrap();
        assert_eq!(claim.disposition, ClaimDisposition::Accepted);
        assert_eq!(claim.proof_status, Some(status));
    }
}

#[test]
fn retraction_cancels_pending_proof_and_late_result_cannot_restore_claim() {
    let mut controller = running(ProofMode::Strict, ObjectiveSense::Minimize);
    let task = bound(&mut controller, 2.0);
    let (_, effects) = submit(
        &mut controller,
        Lane::Adaptive,
        Claim::Retract {
            claim_id: task.claim_id,
        },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect, Effect::CancelProofTask { binding, .. } if *binding == task
    )));
    tick(&mut controller, result(task, ProofStatus::Verified));
    let claim = controller.claim(task.claim_id).unwrap();
    assert_eq!(claim.disposition, ClaimDisposition::Revoked);
    assert_eq!(claim.proof_status, Some(ProofStatus::Cancelled));
    assert!(controller.snapshot().effective.dual.is_none());
}

#[test]
fn strict_rejects_disproved_late_unarchived_and_unsupported_claims() {
    let mut controller = running(ProofMode::Strict, ObjectiveSense::Minimize);
    let disproved = bound(&mut controller, 4.0);
    tick(&mut controller, result(disproved, ProofStatus::Disproved));
    let late = bound(&mut controller, 3.0);
    apply(
        &mut controller,
        result(late, ProofStatus::Verified),
        late.deadline,
    );
    let unarchived = bound(&mut controller, 2.0);
    tick(
        &mut controller,
        Event::ProofFinished {
            result: ProofResult::new(unarchived, ProofStatus::Verified, None),
        },
    );
    for (task, status) in [
        (disproved, ProofStatus::Disproved),
        (late, ProofStatus::Unknown),
        (unarchived, ProofStatus::Error),
    ] {
        let claim = controller.claim(task.claim_id).unwrap();
        assert_eq!(claim.disposition, ClaimDisposition::Rejected);
        assert_eq!(claim.proof_status, Some(status));
    }
    let evidence = Some(ArtifactId::of(b"unsupported claim evidence"));
    for claim in [
        Claim::Infeasible { evidence },
        Claim::Unbounded { evidence },
    ] {
        let (id, effects) = submit(&mut controller, Lane::Adaptive, claim);
        assert_eq!(
            controller.claim(id).unwrap().disposition,
            ClaimDisposition::Rejected
        );
        assert!(
            effects
                .iter()
                .all(|effect| !matches!(effect, Effect::CreateProofTask { .. }))
        );
    }
    assert!(controller.snapshot().effective.dual.is_none());
    assert!(!controller.can_commit());
}

#[test]
fn exiting_lanes_wait_for_pending_proof_until_a_terminal_verdict() {
    let mut controller = running(ProofMode::Strict, ObjectiveSense::Minimize);
    let task = bound(&mut controller, 2.0);
    for lane in [Lane::Adaptive, Lane::Baseline] {
        tick(
            &mut controller,
            Event::LaneExited {
                lane,
                exit: LaneExit {
                    kind: LaneExitKind::Completed,
                    native_status: None,
                    detail: None,
                },
            },
        );
        assert!(!controller.can_commit());
    }
    tick(&mut controller, result(task, ProofStatus::Verified));
    finish(&mut controller, TerminationReason::Exhausted);
    let result = controller.result().unwrap();
    assert_eq!(result.dual_bound, Some(number(2.0)));
    assert_eq!(result.dual_trust, Some(TrustLevel::LeanVerified));
}

#[test]
fn global_deadline_and_user_cancellation_end_pending_proofs() {
    for (event, elapsed, reason) in [
        (
            Event::DeadlineReached,
            TIME_LIMIT,
            TerminationReason::TimeLimit,
        ),
        (
            Event::CancellationRequested,
            TIME_LIMIT - 1,
            TerminationReason::Cancelled,
        ),
    ] {
        let mut controller = running(ProofMode::Strict, ObjectiveSense::Minimize);
        let task = bound_at(&mut controller, 5.0, TIME_LIMIT - 2);
        assert_eq!(task.deadline, TIME_LIMIT);
        let effects = apply(&mut controller, event, elapsed);
        assert!(effects.iter().any(|effect| matches!(
            effect, Effect::CancelProofTask { binding, .. } if *binding == task
        )));
        tick(&mut controller, result(task, ProofStatus::Verified));
        let claim = controller.claim(task.claim_id).unwrap();
        assert_eq!(claim.disposition, ClaimDisposition::Rejected);
        assert_eq!(claim.proof_status, Some(ProofStatus::Cancelled));
        finish(&mut controller, reason);
    }
}

#[test]
fn numerical_incumbent_requires_baseline_bound_for_gap_termination() {
    let mut controller = running(ProofMode::Strict, ObjectiveSense::Minimize);
    let exact = bound(&mut controller, 8.000_000_01);
    tick(&mut controller, result(exact, ProofStatus::Verified));
    let pending = bound(&mut controller, 9.0);
    let solution = ArtifactId::of(b"tolerance-feasible solution");
    let (claim_id, _) = submit(
        &mut controller,
        Lane::Baseline,
        Claim::PrimalSolution { solution },
    );
    let model_id = controller.snapshot().model_id;
    tick(
        &mut controller,
        Event::SolutionVerified {
            claim_id,
            submitted_artifact: solution,
            result: VerificationResult::Accepted {
                solution: VerifiedSolution {
                    model_id,
                    artifact_id: solution,
                    quality: SolutionQuality {
                        objective: number(8.0),
                        max_bound_violation: number(0.000_000_01),
                        max_row_violation: Finite::ZERO,
                        max_integrality_violation: Finite::ZERO,
                    },
                },
            },
        },
    );
    assert_eq!(controller.snapshot().effective.gap, Gap::Unknown);
    assert!(!controller.can_commit());

    let (baseline, _) = submit(
        &mut controller,
        Lane::Baseline,
        Claim::DualBound {
            value: number(8.0),
            evidence: None,
        },
    );
    let effects = finish(&mut controller, TerminationReason::Optimal);
    assert!(effects.iter().any(|effect| matches!(
        effect, Effect::CancelProofTask { binding, .. } if *binding == pending
    )));
    let result = controller.result().unwrap();
    assert_eq!(result.dual_trust, Some(TrustLevel::LeanVerified));
    assert_eq!(result.termination.trust, Some(TrustLevel::SolverReported));
    assert_eq!(result.termination.supporting_claims, [claim_id, baseline]);
}
