//! Goal recovery is dormant until Codex explicitly blocks the current task.
use super::{Controller, Effect, FeedbackKind};
use crate::{
    claim::ClaimDisposition,
    event::{Event, Lane},
    state::{
        AdaptiveGoalState, AgentGoalStatus, EffectiveBounds, LaneStatus, ResumeReason,
        SessionPhase, Termination, TerminationReason,
    },
};

pub(super) struct Blocked {
    bounds: EffectiveBounds,
    idle: bool,
    progress: Option<ResumeReason>,
}

impl Controller {
    pub(super) fn track_recovery(&mut self, event: Event) {
        let s = &mut self.snapshot;
        if s.phase != SessionPhase::Running
            || self.stop.is_some()
            || s.adaptive.status != LaneStatus::Running
        {
            return;
        }
        let now = s.elapsed_ms;
        let count = s.adaptive.goal.as_ref().map_or(0, |g| g.blocked_count);
        if let Event::AdaptiveBlocked { block } = event {
            if block != count + 1 || self.recovery.is_some() {
                return;
            }
            s.adaptive.goal = Some(AdaptiveGoalState {
                status: AgentGoalStatus::Blocked,
                blocked_count: block,
                resume_count: s.adaptive.goal.as_ref().map_or(0, |g| g.resume_count),
                updated_at_ms: now,
                blocked_since_ms: Some(now),
                resume_reason: None,
                resume_event: None,
                last_error: None,
            });
            self.recovery = Some(Blocked {
                bounds: s.effective,
                idle: false,
                progress: (block == 1).then_some(ResumeReason::FirstBlock),
            });
            return;
        }
        let (Some(goal), Some(wait)) = (&mut s.adaptive.goal, &mut self.recovery) else {
            return;
        };
        match event {
            Event::AdaptiveIdle { block } if block == count => wait.idle = true,
            Event::AdaptiveResumed { block } if block == count => {
                goal.resume_count += 1;
                goal.status = AgentGoalStatus::Active;
                goal.updated_at_ms = now;
                goal.blocked_since_ms = None;
                goal.last_error = None;
                self.recovery = None;
            }
            Event::AdaptiveResumeFailed { block, detail }
                if block == count && goal.status == AgentGoalStatus::Resuming =>
            {
                goal.status = AgentGoalStatus::Blocked;
                goal.updated_at_ms = now;
                goal.last_error = Some(detail);
                // A failed RPC cannot retry itself on every token or timer tick.
                wait.bounds = s.effective;
                wait.progress = None;
            }
            _ => {}
        }
    }

    pub(super) fn progress(&mut self, reason: ResumeReason) {
        if let Some(wait) = &mut self.recovery {
            wait.progress = Some(reason);
        }
    }

    // Called after Baseline's independent decision, conflict handling and goal selection.
    pub(super) fn check_recovery(&mut self, effects: &mut Vec<Effect>) {
        let s = &mut self.snapshot;
        let ready = s.can_resume_adaptive();
        let (Some(goal), Some(wait)) = (&mut s.adaptive.goal, &mut self.recovery) else {
            return;
        };
        if goal.status != AgentGoalStatus::Blocked {
            return;
        }
        for effect in effects.iter() {
            match effect {
                Effect::NotifyAdaptive { feedback } => {
                    wait.progress = Some(match feedback.kind {
                        FeedbackKind::ProofGoal => ResumeReason::ProofGoal,
                        FeedbackKind::ProofRejected => ResumeReason::ProofRejected,
                        _ => ResumeReason::ClaimsChanged,
                    });
                }
                Effect::ClaimChanged {
                    disposition: ClaimDisposition::Revoked,
                    ..
                } => {
                    wait.progress = Some(ResumeReason::ClaimsChanged);
                }
                _ => {}
            }
        }
        if !wait.idle || !ready {
            return;
        }
        // Compare against the start of the block so small improvements accumulate.
        // Wake on the first bound or a change of at least the gap tolerance (floor 0.01%).
        let improved = |old: Option<crate::state::AcceptedBound>,
                        new: Option<crate::state::AcceptedBound>,
                        direction: f64| {
            let Some(new) = new.filter(|b| b.source == Lane::Baseline) else {
                return false;
            };
            let Some(old) = old else { return true };
            let delta = s
                .objective_sense
                .normalize(new.value.get() - old.value.get())
                * direction;
            delta
                >= old.value.get().abs().max(1.) * self.config.relative_gap_limit.get().max(0.0001)
        };
        if wait.progress.is_none()
            && (improved(
                wait.bounds.primal.map(|p| p.bound),
                s.effective.primal.map(|p| p.bound),
                -1.,
            ) || improved(wait.bounds.dual, s.effective.dual, 1.))
        {
            wait.progress = Some(ResumeReason::BoundsImproved);
        }
        if let Some(reason) = wait.progress.take() {
            goal.status = AgentGoalStatus::Resuming;
            goal.updated_at_ms = s.elapsed_ms;
            goal.resume_reason = Some(reason);
            goal.resume_event = Some(s.last_event);
            goal.last_error = None;
            effects.push(Effect::ResumeAdaptive {
                block: goal.blocked_count,
                reason,
            });
        } else if s.baseline.status.has_exited() {
            // No producer remains. The driver still drains queued events before committing.
            let reason = if s.baseline.status == LaneStatus::ResourceLimited {
                TerminationReason::ResourceLimit
            } else {
                TerminationReason::Exhausted
            };
            s.provisional = Some(Termination::new(reason, s.elapsed_ms));
        }
    }
}
