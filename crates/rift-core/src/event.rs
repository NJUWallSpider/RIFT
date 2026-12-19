use crate::{ArtifactId, ClaimId, EventId, SessionId, claim::Claim, miplib::VerificationResult};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Baseline,
    Adaptive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneExitKind {
    Completed,
    Failed,
    Cancelled,
    ResourceLimited,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneExit {
    pub kind: LaneExitKind,
    pub native_status: Option<String>,
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Adaptive,
    Observer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input: u64,
    pub cached_input: u64,
    pub output: u64,
    pub reasoning: Option<u64>,
}

impl TokenUsage {
    pub fn total(self) -> u64 {
        self.input.saturating_add(self.output)
    }
}

/// A host-issued revision identifies an immutable Lean submission within this run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelBinding {
    pub revision: u64,
    pub module: String,
    pub declaration: String,
    pub snapshot: ArtifactId,
    pub status: BindingStatus,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingStatus {
    Checking,
    Passed,
    Failed,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    SessionStarted,
    ReplayPreloaded {
        preload_ms: u64,
    },
    ProofGoalPublished {
        goal_id: u64,
        source_ms: u64,
    },
    ProofGoalReady {
        goal_id: u64,
        goal_ms: u64,
    },
    ProofGoalFailed {
        goal_id: u64,
        error: String,
    },
    ProofSubmitted {
        goal_id: u64,
        snapshot: ArtifactId,
    },
    ReplayCompleted {
        goal_id: u64,
        attempt: u64,
        snapshot: ArtifactId,
        outcome: crate::proof::ReplayOutcome,
    },
    BindingUpdated {
        binding: ModelBinding,
    },
    LaneStarted {
        lane: Lane,
    },
    ClaimReceived {
        lane: Lane,
        claim: Claim,
    },
    SolutionVerified {
        claim_id: ClaimId,
        submitted_artifact: ArtifactId,
        result: VerificationResult,
    },
    LaneExited {
        lane: Lane,
        exit: LaneExit,
    },
    BaselineStatusReported {
        native_status: String,
    },
    TokenUsageUpdated {
        agent: AgentKind,
        usage: TokenUsage,
    },
    AdaptiveModelSelected {
        model: String,
    },
    ObserverStarted,
    ObserverModelSelected {
        model: String,
    },
    ObserverReport {
        text: String,
        source: String,
    },
    DeadlineReached,
    CancellationRequested,
    RuntimeFailed {
        detail: String,
    },
    /// Emitted after draining the events already queued at the provisional decision.
    CommitDecision,
    FinalizationCompleted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub id: EventId,
    pub session_id: SessionId,
    pub elapsed_ms: u64,
    #[serde(flatten)]
    pub event: Event,
}
