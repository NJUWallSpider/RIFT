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
    Proof,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    SessionStarted,
    ProofStarted {
        /// Legacy journals had a goal-dependent agent that could not
        /// submit after both solvers had exited without triggering a goal.
        #[serde(default)]
        independent: bool,
    },
    ProofExited {
        detail: Option<String>,
    },
    /// The journal sequence is also the independent goal ID. No active
    /// Adaptive request is consumed or replaced by this submission.
    ProofOffered {
        attempt_id: String,
        snapshot: ArtifactId,
        requested: Option<String>,
    },
    ProofSubmitted {
        attempt: crate::proof::Attempt,
    },
    ProofChecked {
        attempt: crate::proof::Attempt,
        receipt: Option<Box<crate::proof::Receipt>>,
        diagnostic: Option<String>,
    },
    AdaptiveFinished {
        request_id: String,
    },
    MethodReceived {
        artifact: ArtifactId,
    },
    BoundReported {
        value: String,
        evidence: ArtifactId,
    },
    RefutationSubmitted {
        claim_id: ClaimId,
        solution: ArtifactId,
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
