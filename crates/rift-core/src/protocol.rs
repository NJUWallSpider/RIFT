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
    Proof {
        command: ProofCommand,
    },
    Broker {
        command: BrokerCommand,
    },
    PrimalSolution {
        solution_bytes: u64,
    },
    DualBound {
        formal: crate::claim::FormalBound,
        evidence_bytes: u64,
    },
    Infeasible {
        evidence_bytes: u64,
    },
    Unbounded {
        evidence_bytes: u64,
    },
    Retract {
        claim_id: ClaimId,
    },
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
    List {
        offset: usize,
    },
    Read {
        id: String,
        part: BrokerPart,
        offset: u64,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokerPart {
    Model,
    Response,
    Fact,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProofCommand {
    Status {
        id: String,
    },
    Native {
        bytes: u64,
    },
    Prepare {
        bytes: u64,
        kind: String,
        value: Option<String>,
        sense: Option<String>,
    },
    Verify {
        bytes: u64,
        kind: String,
        value: Option<String>,
        sense: Option<String>,
        wait: bool,
    },
}
