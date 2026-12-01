use crate::journal;
use anyhow::{Context, Result, ensure};
use rift_core::{SCHEMA_VERSION, claim::TrustLevel, state::TerminationReason};
use serde::Serialize;
use std::{collections::HashSet, path::PathBuf};

#[derive(Default, Serialize)]
struct ConclusionCounts {
    agent_reported: usize,
    solver_reported: usize,
    independently_verified: usize,
    without_mathematical_conclusion: usize,
}

#[derive(Serialize)]
struct Summary {
    schema_version: u32,
    sessions: usize,
    conclusions: ConclusionCounts,
}

pub fn summarize(directories: &[PathBuf]) -> Result<()> {
    use TerminationReason::{GapLimit, Infeasible, Optimal, Unbounded};
    let mut seen = HashSet::with_capacity(directories.len());
    let mut counts = ConclusionCounts::default();
    for directory in directories {
        let result = journal::replay(directory, |_, _| {})
            .with_context(|| format!("read benchmark session {}", directory.display()))?
            .result;
        ensure!(
            seen.insert(result.session_id),
            "duplicate benchmark session in {}",
            directory.display()
        );
        if matches!(result.status, Optimal | GapLimit | Infeasible | Unbounded) {
            let trust = result.termination.trust.with_context(|| {
                format!("missing conclusion provenance in {}", directory.display())
            })?;
            match trust {
                TrustLevel::AgentReported => counts.agent_reported += 1,
                TrustLevel::SolverReported => counts.solver_reported += 1,
                TrustLevel::MiplibVerified => counts.independently_verified += 1,
            }
        } else {
            counts.without_mathematical_conclusion += 1;
        }
    }
    let summary = Summary {
        schema_version: SCHEMA_VERSION,
        sessions: seen.len(),
        conclusions: counts,
    };
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}
