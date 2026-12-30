use crate::{
    ArtifactId, ModelId, SCHEMA_VERSION, SessionId,
    bounds::ObjectiveSense,
    bounds::{Finite, Gap},
    claim::TrustLevel,
    event::{Lane, LaneExit},
    state::{
        LaneState, LaneStatus, SolveSnapshot, SolveStatistics, Termination, TerminationReason,
    },
};
use serde::{Deserialize, Serialize};

mod consistency;

pub const BEST_SOLUTION: &str = "artifacts/solutions/best.sol";

/// Only the Adaptive-only mode needs a new result and manifest version.
/// The report and worker protocol stays at v3 in both modes.
pub const ADAPTIVE_ONLY_VERSION: u32 = 4;

pub const fn schema_version(no_baseline: bool) -> u32 {
    if no_baseline {
        ADAPTIVE_ONLY_VERSION
    } else {
        SCHEMA_VERSION
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolveResult {
    pub schema_version: u32,
    pub session_id: SessionId,
    pub model_id: ModelId,
    pub status: TerminationReason,
    pub termination: Termination,
    pub elapsed_seconds: f64,
    pub cleanup_seconds: f64,
    pub objective_sense: ObjectiveSense,
    #[serde(default)]
    pub no_verify: bool,
    pub primal_bound: Option<Finite>,
    pub dual_bound: Option<Finite>,
    pub relative_gap: Option<Finite>,
    pub gap: Gap,
    pub primal_source: Option<Lane>,
    pub dual_source: Option<Lane>,
    pub primal_trust: Option<TrustLevel>,
    pub dual_trust: Option<TrustLevel>,
    pub solution_artifact: Option<String>,
    pub solution_hash: Option<ArtifactId>,
    pub baseline: LaneResult,
    pub adaptive: LaneResult,
    #[serde(default)]
    pub proof: crate::proof::ProofState,
    pub proof_finished_ms: Option<u64>,
    pub binding: Option<crate::event::ModelBinding>,
    pub statistics: SolveStatistics,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaneResult {
    pub status: LaneStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<crate::state::AdaptiveGoalState>,
    pub backend: Option<String>,
    pub primal_bound: Option<Finite>,
    pub dual_bound: Option<Finite>,
    pub native_exit: Option<LaneExit>,
    #[serde(default)]
    pub native_status: Option<String>,
}

impl From<&LaneState> for LaneResult {
    fn from(lane: &LaneState) -> Self {
        Self {
            status: lane.status,
            goal: lane.goal.clone(),
            backend: None,
            primal_bound: lane.primal.map(|p| p.bound.value),
            dual_bound: lane.dual.map(|d| d.value),
            native_exit: lane.exit.clone(),
            native_status: lane.native_status.clone(),
        }
    }
}

impl SolveResult {
    pub(crate) fn from_snapshot(snapshot: &SolveSnapshot) -> Option<Self> {
        let termination = snapshot.termination.clone()?;
        let effective = snapshot.effective;
        let primal = effective.primal.map(|p| p.bound);
        let dual = effective.dual;
        Some(Self {
            schema_version: schema_version(snapshot.baseline.status == LaneStatus::Disabled),
            session_id: snapshot.session_id,
            model_id: snapshot.model_id,
            status: termination.reason,
            elapsed_seconds: termination.elapsed_ms as f64 / 1_000.0,
            cleanup_seconds: snapshot.elapsed_ms.saturating_sub(termination.elapsed_ms) as f64
                / 1_000.0,
            termination,
            objective_sense: snapshot.objective_sense,
            no_verify: snapshot.no_verify,
            primal_bound: primal.map(|p| p.value),
            dual_bound: dual.map(|d| d.value),
            relative_gap: effective.gap.finite(),
            gap: effective.gap,
            primal_source: primal.map(|p| p.source),
            dual_source: dual.map(|d| d.source),
            primal_trust: primal.map(|p| p.trust),
            dual_trust: dual.map(|d| d.trust),
            solution_artifact: primal.map(|_| BEST_SOLUTION.into()),
            solution_hash: effective.primal.map(|p| p.solution.artifact_id),
            baseline: (&snapshot.baseline).into(),
            adaptive: (&snapshot.adaptive).into(),
            proof: snapshot.proof.clone(),
            proof_finished_ms: snapshot.proof_finished_ms,
            binding: snapshot.binding.clone(),
            statistics: snapshot.statistics,
        })
    }
}
