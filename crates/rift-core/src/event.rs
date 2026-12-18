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
    Proof,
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

/// One attempt to compare the Lean expansion with the input MPS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpansionCheck {
    pub revision: u64,
    pub status: ExpansionStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpansionStatus {
    Checking,
    Passed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    SessionStarted,
    AgentFinished {
        agent: FinishAgent,
    },
    ProofModelSelected {
        model: String,
    },
    ExpansionCheck {
        check: ExpansionCheck,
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

/// Distinct completion messages sent by the two members of Adaptive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishAgent {
    Solve,
    Proof,
}
