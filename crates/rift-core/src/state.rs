use crate::{
    ClaimId, EventId, ModelId, SessionId,
    bounds::{Finite, Gap, ObjectiveSense},
    claim::TrustLevel,
    event::{Lane, LaneExit, LaneExitKind, TokenUsage},
    miplib::VerifiedSolution,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControllerConfig {
    pub model_id: ModelId,
    pub objective_sense: ObjectiveSense,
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
    pub source: Source,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Baseline,
    Adaptive,
    Witness,
    Verift,
}
impl From<Lane> for Source {
    fn from(lane: Lane) -> Self {
        match lane {
            Lane::Baseline => Self::Baseline,
            Lane::Adaptive => Self::Adaptive,
        }
    }
}
impl Source {
    pub fn lane(self) -> Option<Lane> {
        match self {
            Self::Baseline => Some(Lane::Baseline),
            Self::Adaptive => Some(Lane::Adaptive),
            _ => None,
        }
    }
}
/// Outward-facing lane state in original objective units.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LaneState {
    pub status: LaneStatus,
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
    Optimal,
    GapLimit,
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
    #[serde(default)]
    pub basis: crate::proof::Basis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_id: Option<String>,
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
            basis: Default::default(),
            receipt_id: None,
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
        self.basis = match trust {
            TrustLevel::SolverReported => crate::proof::Basis::Baseline,
            TrustLevel::VeriftAccepted => crate::proof::Basis::Verift,
            _ => crate::proof::Basis::Stop,
        };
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
    #[serde(default)]
    pub proof_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolveSnapshot {
    /// Live scheduling information only. Never evidence in the journal or result.
    #[serde(skip)]
    pub proof_window: Option<crate::controller::ProofWindow>,
    #[serde(default)]
    pub proof: crate::proof::ProofSummary,
    #[serde(default)]
    pub exact: crate::proof::ExactValues,
    #[serde(default)]
    pub proof_token_usage: TokenUsage,
    #[serde(default)]
    pub adaptive_cutoff: Option<EventId>,
    pub session_id: SessionId,
    pub model_id: ModelId,
    pub objective_sense: ObjectiveSense,
    pub phase: SessionPhase,
    pub baseline: LaneState,
    pub adaptive: LaneState,
    pub effective: EffectiveBounds,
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
    pub phase: SessionPhase,
    pub baseline: LaneState,
    pub adaptive: LaneState,
    pub effective: EffectiveBounds,
    pub pending_verifications: usize,
    pub provisional: Option<Termination>,
    pub termination: Option<Termination>,
}

impl SolveSnapshot {
    pub fn adaptive_status(&self) -> AdaptiveStatus {
        AdaptiveStatus {
            session_id: self.session_id,
            model_id: self.model_id,
            objective_sense: self.objective_sense,
            phase: self.phase,
            baseline: self.baseline.clone(),
            adaptive: self.adaptive.clone(),
            effective: if self.termination.is_some() {
                EffectiveBounds::default()
            } else {
                self.effective
            },
            pending_verifications: self.pending_verifications,
            provisional: None,
            termination: None,
        }
    }
}
