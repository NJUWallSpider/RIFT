use crate::{
    ClaimId, ModelId, SCHEMA_VERSION, bounds::Finite, claim::TrustLevel, miplib::VerificationError,
};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = SCHEMA_VERSION;
pub const MAX_CONTROL_FRAME: usize = 64 * 1024;

/// Report IPC carries this header followed by the declared byte streams.
/// A reporter never sends a host file path to the controller.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportRequest {
    pub protocol_version: u32,
    pub request_id: String,
    pub model_id: ModelId,
    #[serde(flatten)]
    pub operation: ReportOperation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReportOperation {
    Proof { command: ProofCommand },
    Broker { command: BrokerCommand },
    PrimalSolution { solution_bytes: u64 },
    DualBound { value: String, evidence_bytes: u64 },
    Method { evidence_bytes: u64 },
    Finish,
    Infeasible { evidence_bytes: u64 },
    Unbounded { evidence_bytes: u64 },
    Retract { claim_id: ClaimId },
    Status,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportResponse {
    pub request_id: String,
    pub claim_id: Option<ClaimId>,
    pub accepted: bool,
    pub trust: Option<TrustLevel>,
    pub effective_dual_bound: Option<Finite>,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_error: Option<VerificationError>,
}

/// The baseline receives no requests after startup. Its private event stream
/// uses these headers, with a raw solution byte stream after an incumbent header.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerMessage {
    Version {
        protocol_version: u32,
        version: String,
    },
    Log {
        text: String,
    },
    Incumbent {
        solution_bytes: u64,
    },
    DualBound {
        value: Finite,
    },
    Progress {
        nodes: u64,
    },
    Finished {
        status: WorkerStatus,
        native_status: String,
        bound: Option<Finite>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerStatus {
    Optimal,
    Infeasible,
    Unbounded,
    InfeasibleOrUnbounded,
    Limit,
    Interrupted,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedOperation {
    Warmup,
    Prefetch,
    CheckLean,
    Verify,
}

/// Untrusted restrictions on a draft. The server supplies the model,
/// installation, issuer, allowed contracts, build identities and storage.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftScope {
    pub expected: serde_json::Value,
    pub policy: serde_json::Value,
    pub reuse: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefetch: Option<Prefetch>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prefetch {
    pub facts: Vec<String>,
    pub workers: u32,
    pub seconds: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProofCommand {
    Status,
    Managed {
        bytes: u64,
        digest: crate::ArtifactId,
        operation: ManagedOperation,
        scope: Box<DraftScope>,
    },
    Events {
        after: u64,
        wait: bool,
    },
    Poll {
        attempt: String,
    },
    Pause {
        attempt: String,
    },
    Resume {
        attempt: String,
    },
    Cancel {
        attempt: String,
    },
    Refute {
        claim: ClaimId,
        bytes: u64,
    },
    Result {
        attempt: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrokerCommand {
    Submit {
        bytes: u64,
        digest: crate::ArtifactId,
    },
    Result {
        task: String,
    },
    Model {
        task: String,
        offset: u64,
    },
    Response {
        task: String,
        offset: u64,
    },
    List,
}
