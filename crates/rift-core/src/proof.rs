use crate::{
    ArtifactId, ClaimId, ModelId, SessionId,
    bounds::{Finite, ObjectiveSense},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofMode {
    #[default]
    Off,
    Shadow,
    Strict,
}

impl std::str::FromStr for ProofMode {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "off" => Ok(Self::Off),
            "shadow" => Ok(Self::Shadow),
            "strict" => Ok(Self::Strict),
            _ => Err("proof mode must be off, shadow, or strict"),
        }
    }
}

impl ProofMode {
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofStatus {
    Pending,
    Verified,
    Disproved,
    Unknown,
    Error,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofSemantics {
    ExactMps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofClaimKind {
    DualBound,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProofBinding {
    pub task_id: Uuid,
    pub session_id: SessionId,
    pub claim_id: ClaimId,
    pub model_hash: ModelId,
    pub claim_kind: ProofClaimKind,
    pub canonical_bound: Finite,
    pub objective_sense: ObjectiveSense,
    pub semantics: ProofSemantics,
    /// Milliseconds from the start of the solve.
    pub deadline: u64,
}

impl ProofBinding {
    pub fn task_id(session: SessionId, claim: ClaimId) -> Uuid {
        Uuid::from_u128(session.0.as_u128() ^ u128::from(claim.0))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProofResult {
    #[serde(flatten)]
    pub binding: ProofBinding,
    pub status: ProofStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_hash: Option<ArtifactId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof_hash: Option<ArtifactId>,
    pub verification_ms: u64,
    /// Agent turn duration including in-turn tools; absent when no turn started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation_ms: Option<u64>,
    /// Active proof engine time, measured from dequeue through the verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ProofResult {
    pub fn new(binding: ProofBinding, status: ProofStatus, detail: Option<String>) -> Self {
        Self {
            binding,
            status,
            target_hash: None,
            proof_hash: None,
            verification_ms: 0,
            generation_ms: None,
            task_ms: None,
            detail,
        }
    }
}
