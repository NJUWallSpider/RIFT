use super::*;

fn direct() -> Run {
    Run::with_mode(ObjectiveSense::Minimize, 0., true)
}

#[test]
fn closes_at_requested_gap_with_checked_primal_and_original_report() {
    for (sense, primal, dual, gap) in [
        (ObjectiveSense::Minimize, 100., 99.99, 0.0001),
        (ObjectiveSense::Maximize, -100., -99.99, 0.0001),
        (ObjectiveSense::Minimize, -100., -100.005, 0.00005),
        (ObjectiveSense::Maximize, 100., 100.005, 0.00005),
        (ObjectiveSense::Minimize, 0., 0., 0.),
    ] {
        let mut run = Run::with_mode(sense, 0.0001, true);
        let bound = run.claim(Lane::Adaptive, agent_bound(dual));
        assert!(!run.controller.can_commit());
        let (solution, checked) = run.pending_primal(Lane::Baseline, primal);
        assert!(!run.controller.can_commit());
        run.event(checked);
        assert!(run.controller.can_commit());
        run.finish(TerminationReason::Optimal);
        let r = run.controller.result().unwrap();
        assert!(r.no_verify);
        assert_eq!(r.termination.trust, Some(TrustLevel::AgentReported));
        assert_eq!(r.termination.supporting_claims, [solution, bound]);
        assert_eq!(r.primal_trust, Some(TrustLevel::MiplibVerified));
        assert_eq!(r.dual_trust, Some(TrustLevel::AgentReported));
        assert_eq!(r.dual_bound, Some(number(dual)));
        assert_eq!(r.relative_gap, Some(number(gap)));
        assert_eq!(r.proof.status, ProofStatus::Idle);
        assert!(r.binding.is_none() && r.proof_finished_ms.is_none());
        assert!(
            !run.journal
                .iter()
                .flat_map(|(_, effects)| effects)
                .any(|e| matches!(e, Effect::ProofGoalChanged { .. }))
        );
    }
}

#[test]
fn qualitative_reports_end_only_the_opted_in_run() {
    for (claim, reason) in [
        (Claim::Infeasible, TerminationReason::Infeasible),
        (Claim::Unbounded, TerminationReason::Unbounded),
    ] {
        let mut normal = Run::min();
        normal.claim(Lane::Adaptive, claim.clone());
        assert_eq!(
            normal.controller.snapshot().proof.status,
            ProofStatus::Preparing
        );
        assert!(!normal.controller.can_commit());
        let mut run = direct();
        let id = run.claim(Lane::Adaptive, claim);
        assert!(run.controller.can_commit());
        run.finish(reason);
        let r = run.controller.result().unwrap();
        assert_eq!(r.termination.trust, Some(TrustLevel::AgentReported));
        assert_eq!(r.termination.supporting_claims, [id]);
        assert_eq!(r.proof, Default::default());
    }
}

#[test]
fn pending_candidates_conflicts_and_retractions_override_reports() {
    let mut run = direct();
    let (_, checked) = run.pending_primal(Lane::Adaptive, 4.);
    let id = run.claim(Lane::Adaptive, Claim::Infeasible);
    assert!(!run.controller.can_commit());
    run.event(checked);
    assert_eq!(
        run.controller.claim(id).unwrap().disposition,
        ClaimDisposition::Revoked
    );
    let weak = run.claim(Lane::Adaptive, agent_bound(3.));
    assert!(!run.controller.can_commit());
    let id = run.claim(Lane::Adaptive, agent_bound(4.));
    assert!(run.controller.can_commit());
    run.claim(Lane::Adaptive, Claim::Retract { claim_id: id });
    assert!(!run.controller.can_commit());
    assert_eq!(
        run.controller.snapshot().effective.dual.unwrap().claim_id,
        weak
    );
    run.claim(Lane::Baseline, solved_bound(4.));
    run.finish(TerminationReason::Optimal);
    assert_eq!(
        run.controller.result().unwrap().termination.trust,
        Some(TrustLevel::SolverReported)
    );
}

#[test]
fn no_verify_never_accepts_an_unchecked_candidate_or_a_late_report() {
    let mut run = direct();
    run.event(Event::BindingUpdated {
        binding: binding(1, BindingStatus::Passed),
    });
    run.event(Event::ReplayPreloaded { preload_ms: 12 });
    run.claim(Lane::Adaptive, agent_bound(4.));
    let (_, mut invalid) = run.pending_primal(Lane::Adaptive, 4.);
    if let Event::SolutionVerified {
        result: VerificationResult::Accepted { solution },
        ..
    } = &mut invalid
    {
        solution.model_id = ModelId::of(b"other");
    }
    run.event(invalid);
    assert!(!run.controller.can_commit());
    assert!(run.controller.snapshot().effective.primal.is_none());
    run.elapsed = run.config.time_limit_ms;
    run.claim(Lane::Adaptive, Claim::Infeasible);
    run.finish(TerminationReason::TimeLimit);
    let r = run.controller.result().unwrap();
    assert!(r.termination.trust.is_none() && r.binding.is_none());
    assert_eq!(r.proof, Default::default());
}

#[test]
fn checked_primal_after_both_workers_exit_can_complete_the_report() {
    let mut run = direct();
    let (_, verified) = run.pending_primal(Lane::Adaptive, 4.);
    run.claim(Lane::Adaptive, agent_bound(4.));
    run.exit(Lane::Baseline, LaneExitKind::Completed);
    run.exit(Lane::Adaptive, LaneExitKind::Completed);
    assert!(!run.controller.can_commit());
    run.event(verified);
    run.finish(TerminationReason::Optimal);
    assert_eq!(
        run.controller.result().unwrap().termination.trust,
        Some(TrustLevel::AgentReported)
    );
}
