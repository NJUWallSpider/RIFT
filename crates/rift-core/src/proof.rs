use crate::{ArtifactId, ClaimId, EventId, ModelId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofGoal {
    pub session_id: crate::SessionId,
    pub policy_id: Option<ArtifactId>,
    pub id: u64,
    pub model_id: ModelId,
    pub issued_seq: EventId,
    pub trigger: ClaimId,
    pub anchor: Option<ClaimId>,
    /// Reduced rational, in the original direction. None requests infeasibility.
    pub requested: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub goal: u64,
    pub id: String,
    pub snapshot: ArtifactId,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub attempt: Attempt,
    pub receipt_id: String,
    pub proved: Option<String>,
    pub level: String,
    pub receipt: String,
    pub bundle: String,
    pub dependencies: serde_json::Value,
    pub policy: serde_json::Value,
    pub toolchain: serde_json::Value,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    Baseline,
    Verift,
    #[default]
    Stop,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofStatus {
    #[default]
    NotRequired,
    NotVerified,
    Verified,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofSummary {
    pub status: ProofStatus,
    pub goal: Option<ProofGoal>,
    pub requested: Option<String>,
    #[serde(flatten)]
    pub evidence: Option<Receipt>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExactValues {
    pub primal: Option<String>,
    pub dual: Option<String>,
    pub gap: Option<String>,
    pub relative_gap_limit: String,
    pub strict_primal: bool,
    pub native_dual_bits: Option<u64>,
    pub witness: bool,
}
