use crate::{
    ClaimId, ModelId, SCHEMA_VERSION, bounds::Finite, claim::TrustLevel, miplib::VerificationError,
};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = SCHEMA_VERSION;
pub const MAX_MODEL_SOURCE: u64 = 256 * 1024 * 1024;
pub const MAX_PROOF_BYTES: u64 = 512 * 1024 * 1024;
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
    ProofFinish {
        goal_id: u64,
        binding_revision: u64,
        archive_bytes: u64,
    },
    SolveModel {
        backend: String,
        options: serde_json::Value,
        model: serde_json::Value,
        archive_bytes: u64,
    },
    ModelBind {
        module: String,
        declaration: String,
        source_bytes: u64,
    },
    PrimalSolution {
        solution_bytes: u64,
    },
    DualBound {
        value: Finite,
    },
    Infeasible,
    Unbounded,
    Retract {
        claim_id: ClaimId,
    },
    Status,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportResponse {
    pub request_id: String,
    pub claim_id: Option<ClaimId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding_revision: Option<u64>,
    pub accepted: bool,
    pub trust: Option<TrustLevel>,
    pub effective_dual_bound: Option<Finite>,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_error: Option<VerificationError>,
}

/// Worker stdout carries these headers and SOL bytes after incumbent headers.
/// With --solution-dir, HiGHS stdin receives one checked ArtifactId per line.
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
