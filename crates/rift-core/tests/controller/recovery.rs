use super::*;
use rift_core::state::{AgentGoalStatus, LaneStatus, ResumeReason};

fn request(effects: &[Effect]) -> Option<ResumeReason> {
    effects.iter().find_map(|effect| match effect {
        Effect::ResumeAdaptive { reason, .. } => Some(*reason),
        _ => None,
    })
}

fn waiting(run: &mut Run) {
    run.event(Event::AdaptiveBlocked { block: 1 });
    assert_eq!(
        request(&run.event(Event::AdaptiveIdle { block: 1 })),
        Some(ResumeReason::FirstBlock)
    );
    run.event(Event::AdaptiveResumed { block: 1 });
    run.event(Event::AdaptiveBlocked { block: 2 });
    assert_eq!(request(&run.event(Event::AdaptiveIdle { block: 2 })), None);
}

#[test]
fn retry_once_then_wait_for_cumulative_progress_in_either_sense() {
    for (sense, sign) in [
        (ObjectiveSense::Minimize, 1.),
        (ObjectiveSense::Maximize, -1.),
    ] {
        let mut run = Run::new(sense, 0.);
        run.claim(Lane::Baseline, solved_bound(sign * 10.));
        waiting(&mut run);
        run.event(Event::AdaptiveBlocked { block: 2 });
        run.event(Event::AdaptiveResumed { block: 1 });
        run.claim(Lane::Baseline, solved_bound(sign * 10.00001));
        assert_eq!(
            run.controller
                .snapshot()
                .adaptive
                .goal
                .as_ref()
                .unwrap()
                .status,
            AgentGoalStatus::Blocked
        );
        run.claim(Lane::Baseline, solved_bound(sign * 10.02));
        let goal = run.controller.snapshot().adaptive.goal.as_ref().unwrap();
        assert_eq!(goal.resume_reason, Some(ResumeReason::BoundsImproved));
        assert_eq!(goal.status, AgentGoalStatus::Resuming);
        run.claim(Lane::Baseline, solved_bound(sign * 11.));
        assert_eq!(request(&run.journal.last().unwrap().1), None);
        run.event(Event::AdaptiveResumed { block: 2 });
        let goal = run.controller.snapshot().adaptive.goal.as_ref().unwrap();
        assert_eq!((goal.blocked_count, goal.resume_count), (2, 2));
        assert!(goal.blocked_since_ms.is_none());
    }
}

#[test]
fn no_retry_until_turn_and_checks_finish_then_resume_for_binding_or_new_goal() {
    let mut run = Run::min();
    waiting(&mut run);
    run.event(Event::BindingUpdated {
        binding: binding(2, BindingStatus::Checking),
    });
    let stale = run.event(Event::BindingUpdated {
        binding: binding(1, BindingStatus::Passed),
    });
    assert_eq!(request(&stale), None);
    let bound = run.event(Event::BindingUpdated {
        binding: binding(2, BindingStatus::Passed),
    });
    assert_eq!(request(&bound), Some(ResumeReason::BindingFinished));
    run.event(Event::AdaptiveResumed { block: 2 });
    run.event(Event::AdaptiveBlocked { block: 3 });
    run.claim(Lane::Adaptive, agent_bound(4.));
    let (_, accepted) = run.pending_primal(Lane::Baseline, 4.);
    assert_eq!(request(&run.event(Event::AdaptiveIdle { block: 3 })), None);
    run.event(accepted);
    run.ready_goal();
    assert_eq!(
        run.controller
            .snapshot()
            .adaptive
            .goal
            .as_ref()
            .unwrap()
            .resume_reason,
        Some(ResumeReason::ProofGoal)
    );
}

#[test]
fn blocking_between_goal_publication_and_compilation_waits_for_the_matching_module() {
    let mut run = Run::min();
    run.event(Event::AdaptiveBlocked { block: 1 });
    run.event(Event::AdaptiveIdle { block: 1 });
    run.event(Event::AdaptiveResumed { block: 1 });
    run.primal(Lane::Adaptive, 4.);
    run.claim(Lane::Adaptive, agent_bound(4.));
    let goal_id = run.controller.snapshot().proof.id().unwrap();
    run.event(Event::ProofGoalPublished {
        goal_id,
        source_ms: 1,
    });
    run.event(Event::AdaptiveBlocked { block: 2 });
    assert_eq!(request(&run.event(Event::AdaptiveIdle { block: 2 })), None);
    let ready = |goal_id| Event::ProofGoalReady {
        goal_id,
        goal_ms: 10,
    };
    assert_eq!(request(&run.event(ready(goal_id - 1))), None);
    assert_eq!(
        request(&run.event(ready(goal_id))),
        Some(ResumeReason::ProofGoal)
    );
    assert_eq!(request(&run.event(ready(goal_id))), None);
}

#[test]
fn blocked_turn_does_not_race_replay_or_discard_its_verdict() {
    for reject in [false, true] {
        let mut run = Run::min();
        run.primal(Lane::Adaptive, 4.);
        run.claim(Lane::Adaptive, agent_bound(4.));
        let mut replay = run.submission();
        run.event(Event::AdaptiveBlocked { block: 1 });
        assert_eq!(request(&run.event(Event::AdaptiveIdle { block: 1 })), None);
        run.exit(Lane::Baseline, LaneExitKind::Completed);
        assert!(!run.controller.can_commit());
        if reject && let Event::ReplayCompleted { outcome, .. } = &mut replay {
            outcome.error = Some("goal_mismatch".into());
        }
        let result = run.event(replay);
        if reject {
            assert_eq!(request(&result), Some(ResumeReason::ProofRejected));
            assert!(!run.controller.can_commit());
        } else {
            assert_eq!(request(&result), None);
            run.finish(TerminationReason::Optimal);
            assert_eq!(
                run.controller.result().unwrap().termination.trust,
                Some(TrustLevel::LeanReplayed)
            );
        }
    }
}

#[test]
fn baseline_can_finish_while_blocked_and_cleanup_keeps_the_history() {
    let mut run = Run::min();
    run.primal(Lane::Adaptive, 4.);
    waiting(&mut run);
    run.claim(Lane::Baseline, solved_bound(4.));
    assert_eq!(request(&run.journal.last().unwrap().1), None);
    let at = run
        .controller
        .snapshot()
        .adaptive
        .goal
        .as_ref()
        .unwrap()
        .blocked_since_ms;
    assert_eq!(run.controller.snapshot().phase, SessionPhase::Finalizing);
    run.event(Event::AdaptiveResumed { block: 2 });
    run.exit(Lane::Adaptive, LaneExitKind::Cancelled);
    run.event(Event::FinalizationCompleted);
    let result = run.controller.result().unwrap();
    assert_eq!(result.termination.trust, Some(TrustLevel::SolverReported));
    assert_eq!(result.adaptive.status, LaneStatus::Cancelled);
    assert_eq!(result.adaptive.goal.unwrap().blocked_since_ms, at);
}

#[test]
fn conflicts_reactivate_and_failed_retries_do_not_spin() {
    let mut run = Run::min();
    run.claim(Lane::Adaptive, agent_bound(5.));
    waiting(&mut run);
    run.primal(Lane::Baseline, 4.);
    assert_eq!(
        run.controller
            .snapshot()
            .adaptive
            .goal
            .as_ref()
            .unwrap()
            .resume_reason,
        Some(ResumeReason::ClaimsChanged)
    );
    run.event(Event::AdaptiveResumeFailed {
        block: 2,
        detail: "unavailable".into(),
    });
    assert_eq!(request(&run.event(Event::AdaptiveIdle { block: 2 })), None);
    run.exit(Lane::Baseline, LaneExitKind::Completed);
    run.finish(TerminationReason::Exhausted);
}

#[test]
fn cancellation_and_deadline_prevent_resume() {
    for stop in [Event::CancellationRequested, Event::DeadlineReached] {
        for requested in [false, true] {
            let mut run = Run::min();
            run.event(Event::AdaptiveBlocked { block: 1 });
            if requested {
                assert!(request(&run.event(Event::AdaptiveIdle { block: 1 })).is_some());
                assert!(run.controller.snapshot().can_resume_adaptive());
            }
            if matches!(stop, Event::DeadlineReached) {
                run.elapsed = run.config.time_limit_ms;
            }
            run.event(stop.clone());
            assert!(!run.controller.snapshot().can_resume_adaptive());
            assert_eq!(request(&run.event(Event::AdaptiveIdle { block: 1 })), None);
            assert!(run.controller.can_commit());
        }
    }
}
