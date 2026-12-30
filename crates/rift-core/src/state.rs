use crate::{
    ClaimId, EventId, ModelId, SessionId,
    bounds::{Finite, Gap, ObjectiveSense},
    claim::TrustLevel,
    event::{Lane, LaneExit, LaneExitKind, ModelBinding, TokenUsage},
    miplib::VerifiedSolution,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControllerConfig {
    pub model_id: ModelId,
    pub objective_sense: ObjectiveSense,
    #[serde(default)]
    pub no_verify: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_baseline: bool,
    pub relative_gap_limit: Finite,
    pub time_limit_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionPhase {
    #[default]
    Preparing,
    Running,
    Finalizing,
    Finished,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneStatus {
    #[default]
    Starting,
    Disabled,
    Running,
    Completed,
    Failed,
    Cancelled,
    ResourceLimited,
}

impl LaneStatus {
    pub fn has_exited(self) -> bool {
        !matches!(self, Self::Starting | Self::Running)
    }
}

impl From<LaneExitKind> for LaneStatus {
    fn from(value: LaneExitKind) -> Self {
        match value {
            LaneExitKind::Completed => Self::Completed,
            LaneExitKind::Failed => Self::Failed,
            LaneExitKind::Cancelled => Self::Cancelled,
            LaneExitKind::ResourceLimited => Self::ResourceLimited,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcceptedBound {
    pub value: Finite,
    pub source: Lane,
    pub trust: TrustLevel,
    pub claim_id: ClaimId,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Incumbent {
    pub bound: AcceptedBound,
    pub solution: VerifiedSolution,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConclusionKind {
    Optimal,
    Infeasible,
    Unbounded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conclusion {
    pub kind: ConclusionKind,
    pub claim_id: ClaimId,
    pub trust: TrustLevel,
}

/// Only created after an explicit Codex blocked notification. The lane may
/// remain alive while the goal waits, or be cancelled during normal cleanup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentGoalStatus {
    Blocked,
    Resuming,
    Active,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeReason {
    FirstBlock,
    BoundsImproved,
    BindingFinished,
    ProofGoal,
    ProofRejected,
    ClaimsChanged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdaptiveGoalState {
    pub status: AgentGoalStatus,
    pub updated_at_ms: u64,
    pub blocked_since_ms: Option<u64>,
    pub blocked_count: u64,
    pub resume_count: u64,
    pub resume_reason: Option<ResumeReason>,
    pub resume_event: Option<EventId>,
    pub last_error: Option<String>,
}

/// Outward-facing lane state in original objective units.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LaneState {
    pub status: LaneStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<AdaptiveGoalState>,
    pub primal: Option<Incumbent>,
    pub dual: Option<AcceptedBound>,
    pub conclusion: Option<Conclusion>,
    pub exit: Option<LaneExit>,
    #[serde(default)]
    pub native_status: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectiveBounds {
    pub primal: Option<Incumbent>,
    pub dual: Option<AcceptedBound>,
    pub gap: Gap,
    pub corrected_dual: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminationReason {
    /// Within tolerance or reported optimal by the native solver. Inspect termination.trust and gap.
    Optimal,
    Infeasible,
    Unbounded,
    TimeLimit,
    ResourceLimit,
    Inconsistent,
    Cancelled,
    Exhausted,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Termination {
    pub reason: TerminationReason,
    pub elapsed_ms: u64,
    pub trust: Option<TrustLevel>,
    pub supporting_claims: Vec<ClaimId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Termination {
    pub(crate) fn new(reason: TerminationReason, elapsed_ms: u64) -> Self {
        Self {
            reason,
            elapsed_ms,
            trust: None,
            supporting_claims: Vec::new(),
            detail: None,
        }
    }

    pub(crate) fn supported_by(
        mut self,
        trust: TrustLevel,
        claims: impl IntoIterator<Item = ClaimId>,
    ) -> Self {
        self.trust = Some(trust);
        self.supporting_claims.extend(claims);
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolveStatistics {
    pub accepted_solutions: u64,
    pub accepted_dual_bounds: u64,
    pub revoked_claims: u64,
    pub conflicts: u64,
    pub adaptive_tokens: u64,
    pub observer_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolveSnapshot {
    pub session_id: SessionId,
    pub model_id: ModelId,
    pub objective_sense: ObjectiveSense,
    #[serde(default)]
    pub no_verify: bool,
    pub phase: SessionPhase,
    pub baseline: LaneState,
    pub adaptive: LaneState,
    pub effective: EffectiveBounds,
    #[serde(default)]
    pub proof: crate::proof::ProofState,
    pub proof_finished_ms: Option<u64>,
    pub binding: Option<ModelBinding>,
    pub adaptive_token_usage: TokenUsage,
    pub observer_token_usage: TokenUsage,
    #[serde(default)]
    pub adaptive_model: Option<String>,
    #[serde(default)]
    pub observer_model: Option<String>,
    pub statistics: SolveStatistics,
    pub elapsed_ms: u64,
    pub remaining_ms: u64,
    pub last_event: EventId,
    pub pending_verifications: usize,
    pub provisional: Option<Termination>,
    pub termination: Option<Termination>,
}

/// Budget-free controller status view exposed to the adaptive lane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdaptiveStatus {
    pub session_id: SessionId,
    pub model_id: ModelId,
    pub objective_sense: ObjectiveSense,
    #[serde(default)]
    pub no_verify: bool,
    pub phase: SessionPhase,
    pub baseline: LaneState,
    pub adaptive: LaneState,
    pub effective: EffectiveBounds,
    #[serde(default)]
    pub proof: crate::proof::ProofState,
    pub proof_finished_ms: Option<u64>,
    pub binding: Option<ModelBinding>,
    pub pending_verifications: usize,
    pub provisional: Option<Termination>,
    pub termination: Option<Termination>,
}

impl SolveSnapshot {
    /// Recheck the same conditions when scheduling recovery and after the
    /// asynchronous Codex goal lookup. Either lane can finish in between.
    pub fn can_resume_adaptive(&self) -> bool {
        use crate::{event::BindingStatus, proof::ProofStatus};

        self.phase == SessionPhase::Running
            && self.remaining_ms > 0
            && self.adaptive.status == LaneStatus::Running
            && self
                .adaptive
                .goal
                .as_ref()
                .is_some_and(|g| g.status != AgentGoalStatus::Active)
            && self
                .provisional
                .as_ref()
                .is_none_or(|t| !self.no_verify && t.trust == Some(TrustLevel::AgentReported))
            && self.pending_verifications == 0
            && self
                .binding
                .as_ref()
                .is_none_or(|b| b.status != BindingStatus::Checking)
            && !matches!(
                self.proof.status,
                ProofStatus::Preparing | ProofStatus::Replaying | ProofStatus::Verified
            )
    }

    pub fn adaptive_status(&self) -> AdaptiveStatus {
        // Keep control frames bounded. Complete dependency lists live in the journal and result.
        let mut proof = self.proof.clone();
        if let Some(outcome) = &mut proof.replay
            && serde_json::to_vec(&outcome)
                .is_ok_and(|data| data.len() > crate::protocol::MAX_CONTROL_FRAME / 2)
        {
            outcome.solver_dependencies.clear();
            outcome.dependencies.clear();
            outcome.native_axioms.clear();
        }
        AdaptiveStatus {
            session_id: self.session_id,
            model_id: self.model_id,
            objective_sense: self.objective_sense,
            no_verify: self.no_verify,
            phase: self.phase,
            baseline: self.baseline.clone(),
            adaptive: self.adaptive.clone(),
            effective: self.effective,
            proof,
            proof_finished_ms: self.proof_finished_ms,
            binding: self.binding.clone(),
            pending_verifications: self.pending_verifications,
            provisional: self.provisional.clone(),
            termination: self.termination.clone(),
        }
    }
}
