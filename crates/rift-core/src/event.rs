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
    /// Identity of the bound declaration closure, or of the host-supplied
    /// BaseModel.olean for a direct MPS translation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_model_hash: Option<ArtifactId>,
    pub status: BindingStatus,
    pub detail: String,
}

impl ModelBinding {
    pub fn for_proof(binding: Option<&Self>) -> Result<&Self, &'static str> {
        let b = binding
            .ok_or("binding_required: run rift model bind --module BaseModel --decl baseModel")?;
        if b.declaration != "baseModel" {
            return Err("binding_required: bind the top-level baseModel used by solution");
        }
        match b.status {
            BindingStatus::Checking => Err("binding_pending: wait for binding.status = passed"),
            BindingStatus::Failed | BindingStatus::Interrupted => {
                Err("binding_required: check binding.detail, correct the model and bind again")
            }
            BindingStatus::Translated
                if b.module == "BaseModel" && b.revision == 1 && b.base_model_hash.is_some() =>
            {
                Ok(b)
            }
            BindingStatus::Translated => Err("invalid fixed input module"),
            BindingStatus::Passed if b.base_model_hash.is_some() => Ok(b),
            BindingStatus::Passed => Err("binding_required: missing model identity, bind again"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingStatus {
    /// Host translated the input directly. No equivalence check took place.
    Translated,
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
        binding_revision: u64,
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
    AdaptiveBlocked {
        block: u64,
    },
    /// The blocked turn and its pending managed solves have drained.
    AdaptiveIdle {
        block: u64,
    },
    AdaptiveResumed {
        block: u64,
    },
    AdaptiveResumeFailed {
        block: u64,
        detail: String,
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
