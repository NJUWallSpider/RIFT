use crate::{
    ArtifactId, ClaimId, bounds::Finite, event::Lane, miplib::VerifiedSolution, proof::ProofStatus,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    MiplibVerified,
    SolverReported,
    AgentReported,
    LeanVerified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimDisposition {
    Pending,
    Accepted,
    Rejected,
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Claim {
    PrimalSolution {
        solution: ArtifactId,
    },
    DualBound {
        value: Finite,
        evidence: Option<ArtifactId>,
    },
    Infeasible {
        evidence: Option<ArtifactId>,
    },
    /// A native optimal status on the private baseline channel.
    Optimal {
        solution: ClaimId,
        bound: Finite,
        evidence: Option<ArtifactId>,
    },
    Unbounded {
        evidence: Option<ArtifactId>,
    },
    Retract {
        claim_id: ClaimId,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClaimRecord {
    pub id: ClaimId,
    pub source: Lane,
    pub elapsed_ms: u64,
    pub claim: Claim,
    pub trust: TrustLevel,
    pub disposition: ClaimDisposition,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<VerifiedSolution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_status: Option<ProofStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
