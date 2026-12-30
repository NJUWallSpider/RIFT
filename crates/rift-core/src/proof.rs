//! Host-owned objectives and immutable submission identities.
use crate::{
    ArtifactId,
    bounds::{Finite, Gap},
};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProofStatus {
    #[default]
    Idle,
    Preparing,
    AwaitingProof,
    Replaying,
    Rejected,
    Verified,
    Interrupted,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GoalKind {
    LowerBound,
    Infeasible,
    Unbounded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProofGoal {
    pub goal_id: u64,
    pub module: String,
    pub theorem: String,
    pub kind: GoalKind,
    /// Exact rational in minimization units. None for qualitative goals.
    pub target: Option<String>,
    /// Rounded display value in original units.
    pub dual: Option<Finite>,
}

/// One conditional argument of solution, backed by a host-managed solve.
/// Bounds in the theorem and normalized_bound are both in minimization units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolverDependency {
    pub position: usize,
    pub kind: GoalKind,
    pub required: Option<String>,
    pub normalized_bound: Option<String>,
    pub session_id: crate::SessionId,
    pub request_id: String,
    pub solver: String,
    pub solver_version: String,
    pub native_status: String,
    pub bound_source: Option<String>,
    pub sense: String,
    pub offset: String,
    pub model_hash: String,
    pub backend_model_hash: String,
    pub adapter_hash: String,
    pub native_hash: String,
    pub receipt_hash: String,
    pub model_key: String,
    pub snapshot_hash: String,
    pub registration_ms: u64,
    pub expansion_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayOutcome {
    pub error: Option<String>,
    pub binding_revision: Option<u64>,
    pub base_model_hash: Option<ArtifactId>,
    pub read_ms: u64,
    pub kernel_ms: u64,
    pub audit_ms: u64,
    pub total_ms: u64,
    pub declarations: u64,
    pub dependencies: Vec<String>,
    pub native_axiom_count: usize,
    pub native_axioms: Vec<String>,
    pub solver_premise_count: usize,
    pub solver_check_ms: u64,
    pub solver_dependencies: Vec<SolverDependency>,
}

impl ReplayOutcome {
    /// Bind accepted evidence to the current model revision and session.
    pub(crate) fn check_context(
        &self,
        binding: Option<&crate::event::ModelBinding>,
        session: crate::SessionId,
    ) -> Result<(), &'static str> {
        if !crate::event::ModelBinding::for_proof(binding).is_ok_and(|b| {
            Some(b.revision) == self.binding_revision && b.base_model_hash == self.base_model_hash
        }) {
            return Err(
                "binding_mismatch: the submitted baseModel, module or dependencies differ from the passed binding. Rebuild the matching modules or bind the updated model and resubmit.",
            );
        }
        if self.solver_dependencies.len() != self.solver_premise_count
            || self
                .solver_dependencies
                .iter()
                .enumerate()
                .any(|(i, d)| d.position != i + 1 || d.session_id != session)
        {
            return Err("solver_premise: missing or foreign session record");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProofState {
    pub status: ProofStatus,
    #[serde(flatten)]
    pub goal: Option<ProofGoal>,
    pub attempts: u64,
    pub snapshot: Option<ArtifactId>,
    pub last_error: Option<String>,
    pub preload_ms: Option<u64>,
    pub source_ms: Option<u64>,
    pub goal_ms: Option<u64>,
    pub replay: Option<ReplayOutcome>,
    pub native_decide_recomputed: bool,
}

impl ProofState {
    pub fn id(&self) -> Option<u64> {
        self.goal.as_ref().map(|g| g.goal_id)
    }

    pub fn accepts(&self) -> bool {
        self.goal_ms.is_some()
            && matches!(
                self.status,
                ProofStatus::AwaitingProof | ProofStatus::Rejected
            )
    }
}

// Display for finite f64 is its shortest round-tripping decimal, without exponents.
// Compare the same rational used to print the Lean goal, including at the boundary.
fn decimal(n: Finite) -> BigRational {
    let value = n.get().to_string();
    let scale = value.split_once('.').map_or(0, |(_, frac)| frac.len());
    let mantissa: BigInt = value.replace('.', "").parse().expect("finite decimal");
    BigRational::new(mantissa, BigInt::from(10).pow(scale as u32))
}

pub(crate) fn threshold(primal: Finite, tolerance: Finite) -> BigRational {
    let p = decimal(primal);
    &p - p.abs() * decimal(tolerance)
}

pub(crate) fn closes(primal: Finite, dual: Finite, tolerance: Finite) -> bool {
    decimal(dual) >= threshold(primal, tolerance)
}

pub(crate) fn display(target: &BigRational) -> Option<Finite> {
    target.to_f64().and_then(|v| v.try_into().ok())
}

// Compute the certified gap before rounding the rational threshold for display.
pub(crate) fn certified_gap(primal: Finite, target: &str) -> Gap {
    exact_gap(
        decimal(primal),
        target.parse().expect("controller-generated rational"),
    )
}

/// Keep the displayed gap consistent with the decimal closure test.
pub(crate) fn reported_gap(primal: Finite, dual: Finite) -> Gap {
    exact_gap(decimal(primal), decimal(dual))
}

fn exact_gap(p: BigRational, d: BigRational) -> Gap {
    if p == d {
        return Gap::Finite(Finite::ZERO);
    }
    if p.is_zero() {
        return Gap::Infinite;
    }
    display(&((&p - d).abs() / p.abs())).map_or(Gap::Infinite, Gap::Finite)
}
