use crate::{ArtifactId, ClaimId, bounds::Finite, event::Lane, miplib::VerifiedSolution};
use serde::{Deserialize, Serialize};

/// Keep the exact decimal through IPC, the journal, and the proof statement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormalBound {
    pub decimal: String,
    pub optimal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    MiplibVerified,
    SolverReported,
    AgentReported,
    Kernel,
    Native,
    Solver,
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
    /// A frozen submission against a specific Controller-issued target.
    Proof {
        target: ClaimId,
        evidence: ArtifactId,
    },
    PrimalSolution {
        solution: ArtifactId,
    },
    DualBound {
        value: Finite,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        formal: Option<FormalBound>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
