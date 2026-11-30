use crate::{ArtifactId, ClaimId, bounds::Finite, event::Lane, verifier::VerifiedSolution};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    Verified,
    SolverReported,
    AgentReported,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustPolicy {
    #[default]
    AgentTrusted,
    Conservative,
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
    Optimal {
        solution: ClaimId,
        bound: Finite,
        evidence: Option<ArtifactId>,
    },
    /// Only available on the private baseline channel, with feasibility established.
    Unbounded,
    Retract {
        claim_id: ClaimId,
    },
}

impl Claim {
    pub(crate) fn unchecked_math(&self) -> bool {
        matches!(
            self,
            Self::DualBound { .. } | Self::Optimal { .. } | Self::Infeasible { .. }
        )
    }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
