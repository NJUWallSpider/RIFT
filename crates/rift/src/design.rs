//! Paper experiments selected by the launcher before a solve starts.
use anyhow::{Result, bail};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Design {
    AdaptiveOnly,
    SolverOrchestration,
    NoDirectStructuralBinding,
    SolverOnlyLean,
}

static DESIGN: OnceLock<Design> = OnceLock::new();

pub fn init() -> Result<()> {
    let Some(value) = std::env::var_os("RIFT_EXPERIMENT_DESIGN") else {
        return Ok(());
    };
    let design = match value.to_str() {
        Some("adaptive-only") => Design::AdaptiveOnly,
        Some("solver-orchestration") => Design::SolverOrchestration,
        Some("solver-only-lean") => Design::SolverOnlyLean,
        Some("no-direct-structural-binding") => Design::NoDirectStructuralBinding,
        _ => bail!("invalid RIFT_EXPERIMENT_DESIGN"),
    };
    DESIGN
        .set(design)
        .map_err(|_| anyhow::anyhow!("experiment already configured"))
}

pub fn selected() -> Option<Design> {
    DESIGN.get().copied()
}
pub fn adaptive_only() -> bool {
    selected() == Some(Design::AdaptiveOnly)
}
pub fn orchestration() -> bool {
    selected() == Some(Design::SolverOrchestration)
}

pub fn fixed_base() -> bool {
    selected() == Some(Design::NoDirectStructuralBinding) || solver_only_lean()
}

pub fn solver_only_lean() -> bool {
    selected() == Some(Design::SolverOnlyLean)
}

/// The exporter for managed solver calls is also used by the binding worker.
/// Keep the solver service available when the original model has no binding API.
pub fn solver_export_script() -> &'static str {
    if solver_only_lean() {
        "solver_export.py"
    } else {
        "bind.py"
    }
}
