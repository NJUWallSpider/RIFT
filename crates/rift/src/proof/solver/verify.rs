use super::*;
use anyhow::bail;
use num_rational::BigRational;
use rift_core::proof::SolverDependency;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Deserialize)]
pub(super) struct Premise {
    pub(super) kind: GoalKind,
    pub(super) required: Option<String>,
}

#[derive(Deserialize)]
struct Checked {
    solution_module: String,
    model_groups: Vec<usize>,
    model_summaries: Vec<String>,
    premises: Vec<Premise>,
}

// Only explain a failed lookup. Neither summaries nor partial matches are
// evidence. The session-local model key is still required for every premise.
fn mismatch(records: &[Arc<Record>], model: &str, declarations: &str, application: &str) -> String {
    let bindings = records.iter().map(|r| &r.receipt.binding);
    let reason = if bindings.clone().any(|b| b.application_hash == application) {
        "model definition or data dependencies changed".to_owned()
    } else {
        let available: BTreeSet<_> = bindings
            .filter(|b| b.declarations_hash == declarations)
            .map(|b| b.model_summary.as_str())
            .take(8)
            .collect();
        if available.is_empty() {
            "no solve with the same declaration closure".to_owned()
        } else {
            format!(
                "model arguments differ. Available examples: {}",
                available.into_iter().collect::<Vec<_>>().join(", ")
            )
        }
    };
    format!(
        "no matching model for {model} among {} session records: {reason}",
        records.len()
    )
}

impl Premise {
    fn description(&self, index: usize) -> String {
        let prop = match self.kind {
            GoalKind::LowerBound => {
                format!("IsLowerBound {}", self.required.as_deref().unwrap_or("?"))
            }
            GoalKind::Infeasible => "IsInfeasible".into(),
            GoalKind::Unbounded => "IsUnboundedBelow".into(),
        };
        format!("premise {} ({prop})", index + 1)
    }
}

impl Record {
    pub(super) fn supports(&self, premise: &Premise) -> Result<Option<String>> {
        let raw = &self.receipt.raw;
        let status = (
            self.receipt.solver.as_str(),
            raw.status.as_str(),
            raw.native_status.as_str(),
        );
        let valid = match premise.kind {
            GoalKind::Infeasible => matches!(
                status,
                ("highs", "infeasibleReported", "kInfeasible")
                    | ("cpSat", "infeasibleReported", "INFEASIBLE")
            ),
            GoalKind::Unbounded => matches!(status, ("highs", "unboundedReported", "kUnbounded")),
            GoalKind::LowerBound => {
                let valid = match raw.bound_source.as_deref() {
                    Some("lp_dual_rational") => {
                        matches!(status, ("highs", "optimalReported", "kOptimal"))
                    }
                    Some("mip_dual_bound") => matches!(
                        status,
                        ("highs", "optimalReported", "kOptimal")
                            | ("highs", "timeLimit", "kTimeLimit")
                            | (
                                "highs",
                                "resourceLimit",
                                "kSolutionLimit" | "kIterationLimit" | "kMemoryLimit"
                            )
                    ),
                    Some("best_objective_bound" | "constant_objective") => matches!(
                        status,
                        ("cpSat", "optimalReported", "OPTIMAL")
                            | ("cpSat", "feasibleReported", "FEASIBLE")
                    ),
                    _ => false,
                };
                ensure!(
                    valid,
                    "{} has no authorized global bound",
                    raw.native_status
                );
                let bound: BigRational = raw
                    .best_bound
                    .as_deref()
                    .context("no global bound")?
                    .parse()?;
                let normalized = match self.sense.as_str() {
                    "min" => bound,
                    "max" => -bound,
                    _ => bail!("unknown objective direction"),
                };
                let required: BigRational = premise
                    .required
                    .as_deref()
                    .context("no required bound")?
                    .parse()?;
                ensure!(
                    normalized >= required,
                    "normalized bound {normalized} < {required} ({})",
                    self.sense
                );
                return Ok(Some(normalized.to_string()));
            }
        };
        ensure!(
            valid && premise.required.is_none(),
            "found {} ({})",
            raw.native_status,
            raw.status
        );
        Ok(None)
    }

    fn dependency(
        &self,
        position: usize,
        premise: &Premise,
        normalized_bound: Option<String>,
    ) -> SolverDependency {
        let r = &self.receipt;
        SolverDependency {
            position,
            kind: premise.kind,
            required: premise.required.clone(),
            normalized_bound,
            session_id: r.session_id,
            request_id: r.request_id.clone(),
            solver: r.solver.clone(),
            solver_version: r.solver_version.clone(),
            native_status: r.raw.native_status.clone(),
            bound_source: r.raw.bound_source.clone(),
            sense: self.sense.clone(),
            offset: self.offset.clone(),
            model_hash: r.model_hash.clone(),
            backend_model_hash: r.backend_model_hash.clone(),
            adapter_hash: r.adapter_hash.clone(),
            native_hash: r.native_hash.clone(),
            receipt_hash: self.receipt_hash.clone(),
            model_key: r.binding.model_key.clone(),
            snapshot_hash: r.binding.snapshot_hash.clone(),
            registration_ms: r.binding.registration_ms,
            expansion_ms: r.binding.expansion_ms,
        }
    }
}

impl Replay {
    // No default for premises. A stale server missing this field must not
    // turn a conditional theorem into an unconditional success.
    pub(in crate::proof) async fn discharge(
        &self,
        line: &str,
        dir: &Path,
        outcome: &mut ReplayOutcome,
    ) -> Result<()> {
        let checked: Checked = serde_json::from_str(line).context("missing kernel premise list")?;
        ensure!(
            outcome.dependencies.contains(&checked.solution_module),
            "unknown solution module"
        );
        outcome.solver_premise_count = checked.premises.len();
        if checked.premises.is_empty() {
            return Ok(());
        }
        let start = Instant::now();
        let result = self.match_records(checked, dir, outcome).await;
        outcome.solver_check_ms = elapsed(start);
        if let Err(e) = result {
            outcome.error = Some(
                format!("solver_premise: {e:#}")
                    .chars()
                    .take(2000)
                    .collect(),
            );
        }
        Ok(())
    }

    // There is no exporter or solver on this path, even on the first attempt.
    async fn match_records(
        &self,
        checked: Checked,
        dir: &Path,
        outcome: &mut ReplayOutcome,
    ) -> Result<()> {
        let records = self.solvers.records.lock().unwrap().clone();
        ensure!(
            !records.is_empty(),
            "{}: no managed solves in this session. Run HiGHS.solve or CPSAT.solve for the model.",
            checked.premises[0].description(0)
        );
        let home = dir.to_owned();
        let service = self.solvers.clone();
        outcome.solver_dependencies =
            tokio::task::spawn_blocking(move || service.resolve(&records, checked, &home))
                .await??;
        Ok(())
    }
}

impl Service {
    fn resolve(
        &self,
        records: &[Arc<Record>],
        checked: Checked,
        dir: &Path,
    ) -> Result<Vec<SolverDependency>> {
        ensure!(
            checked.premises.len() == checked.model_groups.len()
                && checked.premises.len() == checked.model_summaries.len(),
            "missing model identity"
        );
        let mut groups = HashMap::new();
        let mut validated = HashSet::new();
        let mut snapshots = HashSet::new();
        let mut dependencies = Vec::new();
        for (i, (premise, group)) in checked
            .premises
            .iter()
            .zip(checked.model_groups)
            .enumerate()
        {
            if let std::collections::hash_map::Entry::Vacant(entry) = groups.entry(group) {
                entry.insert(sha(&dir.join(format!(".deps-{group}")))?);
            }
            let application = sha(&dir.join(format!(".model-{i}")))?;
            let mut failures = BTreeSet::new();
            let mut found = None;
            for record in records {
                let r = &record.receipt;
                let key = register::model_key(
                    &self.library_hash,
                    &r.solver,
                    &groups[&group],
                    &application,
                );
                if key != r.binding.model_key {
                    continue;
                }
                if !snapshots.contains(&r.binding.snapshot_hash) {
                    if let Err(e) = record.check_snapshot() {
                        failures.insert(format!("{}: {e:#}", r.solver));
                        continue;
                    }
                    snapshots.insert(&r.binding.snapshot_hash);
                }
                if !validated.contains(&r.request_id) {
                    if let Err(e) =
                        record.validate(&self.published().join(&r.request_id), self.session)
                    {
                        failures.insert(format!("{}: {e:#}", r.solver));
                        continue;
                    }
                    validated.insert(&r.request_id);
                }
                match record.supports(premise) {
                    Ok(bound) => {
                        found = Some(record.dependency(i + 1, premise, bound));
                        break;
                    }
                    Err(e) => {
                        failures.insert(format!("{}: {e:#}", r.solver));
                    }
                }
            }
            let Some(dep) = found else {
                if failures.is_empty() {
                    failures.insert(mismatch(
                        records,
                        &checked.model_summaries[i],
                        &groups[&group],
                        &application,
                    ));
                }
                let detail = failures.into_iter().collect::<Vec<_>>().join(", ");
                bail!("{}: {detail}", premise.description(i));
            };
            dependencies.push(dep);
        }
        Ok(dependencies)
    }
}
