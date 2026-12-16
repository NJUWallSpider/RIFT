//! Only a fully checked host receipt can be sent to the Controller.
//! The caller can narrow policy, never replace pins, libraries or state.
use super::{Engine, Job, read, receipt};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    exact::rational,
    protocol::{DraftScope, ManagedOperation},
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn restrict(scope: &DraftScope, approved: &Value, reuse: &str) -> Result<()> {
    ensure!(
        matches!(scope.reuse.as_str(), "authorized" | "off" | "only")
            && (reuse == "authorized" || scope.reuse == reuse),
        "unapproved reuse mode"
    );
    restrict_policy(&scope.policy, approved)
}
pub(super) fn restrict_policy(p: &Value, approved: &Value) -> Result<()> {
    ensure!(
        p.as_object().is_some_and(|o| o.len() == 8)
            && p["epoch"] == approved["epoch"]
            && p["domain"] == approved["domain"]
            && p["issuers"] == json!([]),
        "draft cannot change trust domain or issuer"
    );
    for k in ["allow_numeric_oracle", "native", "allow_stronger"] {
        ensure!(
            p[k] == false || (p[k] == true && approved[k] == true),
            "unapproved {k}"
        );
    }
    ensure!(
        matches!(p["reuse"].as_str(), Some("authorized" | "off" | "only")),
        "unapproved reuse mode"
    );
    let solvers = p["solvers"].as_array().context("expected solver list")?;
    ensure!(solvers.len() <= 3, "too many solver authorizations");
    for s in solvers {
        ensure!(
            s.as_object().is_some_and(|o| o.len() == 3)
                && approved["solvers"]
                    .as_array()
                    .context("invalid pins")?
                    .iter()
                    .any(|a| a["backend"] == s["backend"]
                        && a["contract"] == s["contract"]
                        && (s["build"] == "installed" || a["build"] == s["build"])),
            "unauthorized solver"
        );
    }
    Ok(())
}

/// Read only the requested theorem from frozen data. The worker still
/// independently pins and validates the model, policy and proof.
pub(crate) fn requested_claim(claim: &Value) -> Result<Option<String>> {
    ensure!(
        claim["model"] == "source",
        "expected a claim on the original model"
    );
    match claim["kind"].as_str() {
        Some("DUAL_BOUND") => {
            let bound = rational(claim["bound"].as_str().context("missing bound")?)
                .context("not an exact dual bound")?;
            ensure!(
                rift_core::exact::display(&bound).is_some(),
                "non-finite bound"
            );
            Ok(Some(bound.to_string()))
        }
        Some("INFEASIBLE") => Ok(None),
        _ => bail!("unsupported verification request"),
    }
}

impl Engine {
    pub(super) async fn pin_draft(
        &self,
        job: &mut Job,
        path: &Path,
        scope: &DraftScope,
        dir: &Path,
    ) -> Result<Value> {
        ensure!(
            job.attempt.goal == 0,
            "a draft cannot target a Controller goal"
        );
        job.requested = requested_claim(&scope.expected)?;
        fs::create_dir(dir)?;
        self.pins(job, dir, Some(path)).await?;
        ensure!(
            read(&dir.join("claim.json"))? == scope.expected,
            "noncanonical request"
        );
        let policy = dir.join("policy.json");
        let approved = read(&policy)?;
        restrict(scope, &approved, &self.settings.reuse)?;
        crate::session::write_json(&policy, &scope.policy)?;
        Ok(approved)
    }

    pub async fn managed_draft(
        &self,
        mut job: Job,
        path: &Path,
        operation: ManagedOperation,
        scope: &DraftScope,
        public: &Path,
    ) -> Result<Value> {
        ensure!(operation != ManagedOperation::Warmup, "warmup has no draft");
        let dir = path.join("managed");
        let approved = self.pin_draft(&mut job, path, scope, &dir).await?;
        let mut cmd = self.verift(&dir)?;
        if operation == ManagedOperation::Prefetch {
            let options = scope
                .prefetch
                .as_ref()
                .context("missing prefetch options")?;
            ensure!(
                (1..=self.resources.threads).contains(&options.workers)
                    && (1..=86400).contains(&options.seconds),
                "prefetch exceeds host limits"
            );
            ensure!(
                (1..=64).contains(&options.facts.len())
                    && options.facts.iter().all(|n| !n.is_empty()
                        && n.len() <= 128
                        && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')),
                "invalid fact slots"
            );
            cmd.args(["--reuse", &scope.reuse, "solve", "--case"])
                .arg(path.join("case/case.json"))
                .arg("--workers")
                .arg(options.workers.to_string())
                .arg("--time-limit")
                .arg(options.seconds.to_string())
                .arg("--facts")
                .arg(options.facts.join(","));
            let outcome = self.execute(cmd, &dir, "prefetch").await;
            let report = read(&dir.join("prefetch.log"))?;
            ensure!(
                report.get("receipt_id").is_none() && report.get("bundle").is_none(),
                "unexpected prefetch output"
            );
            if !matches!(report["status"].as_str(), Some("rejected" | "unverified")) {
                outcome?;
                ensure!(
                    report["status"] == "resolved"
                        && report["format"] == "verift-solve-v3"
                        && report["statement_id"].is_string()
                        && report["snapshot_id"].is_string()
                        && report["uses"]
                            .as_array()
                            .is_some_and(|uses| uses.len() == options.facts.len()),
                    "invalid fact response"
                );
                check_builds(&approved, &report)?;
            }
            let mut summary = json!({"status":report["status"],"draft":true,"fact_hits":report["fact_hits"],
                "fact_count":options.facts.len(),"code":report["code"],
                "solver_run_us":report["metrics"]["solver_run_us"]});
            summary["digest"] = project(public, &job.attempt.id, report)?;
            return Ok(summary);
        }
        if operation == ManagedOperation::CheckLean {
            cmd.args(["--reuse", &scope.reuse, "check-case", "--case"])
                .arg(path.join("case/case.json"))
                .arg("--proof-dir")
                .arg(path.join("proof"));
            let outcome = self.execute(cmd, &dir, "check-lean").await;
            let report = read(&dir.join("check-lean.log"))?;
            if report["status"] != "rejected" {
                outcome?;
            }
            ensure!(
                matches!(report["status"].as_str(), Some("checked" | "rejected"))
                    && report["toolchain_id"] == self.doctor["kernel"]["toolchain_id"]
                    && report["statement_id"].is_string()
                    && report["network"] == false
                    && report.get("receipt_id").is_none()
                    && report.get("bundle").is_none(),
                "invalid Lean editor response: {}",
                report["detail"]
            );
            let mut summary = json!({"status":report["status"],"draft":true,"code":report["code"]});
            if let Some(error) = lean_error(&report) {
                summary["lean_error"] = error;
            }
            summary["digest"] = project(public, &job.attempt.id, report)?;
            return Ok(summary);
        }
        bail!("operation is not a draft")
    }

    pub async fn managed_verify(
        &self,
        job: &Job,
        path: &Path,
        scope: &DraftScope,
        public: &Path,
        control: &super::Control,
    ) -> Result<(rift_core::proof::Receipt, Value)> {
        control.progress("pinning");
        let root = path
            .parent()
            .and_then(Path::parent)
            .context("invalid snapshot root")?;
        let dir = root.join("proof").join(&job.attempt.id);
        fs::create_dir_all(dir.parent().unwrap())?;
        fs::create_dir(&dir)?;
        self.pins(job, &dir, Some(path)).await?;
        ensure!(
            read(&dir.join("claim.json"))? == scope.expected,
            "noncanonical request"
        );
        let policy = dir.join("policy.json");
        let approved = read(&policy)?;
        restrict(scope, &approved, &self.settings.reuse)?;
        crate::session::write_json(&policy, &scope.policy)?;
        let mut cmd = self.verift(&dir)?;
        cmd.args(["--reuse", &scope.reuse, "verify", "--case"])
            .arg(path.join("case/case.json"))
            .arg("--proof-dir")
            .arg(path.join("proof"))
            .arg("--out")
            .arg(dir.join("receipt.json"));
        self.execute_with(cmd, &dir, "verift", Some(control))
            .await?;
        control.progress("finalizing");
        let mut report = read(&dir.join("receipt.json"))?;
        let verified = receipt::validate(&dir, job, &self.doctor["kernel"]["toolchain_id"], false)?;
        ensure!(
            report["evidence_reuse"] == scope.reuse,
            "wrong verification reuse"
        );
        check_builds(&approved, &report)?;
        report
            .as_object_mut()
            .context("invalid report")?
            .remove("bundle");
        let mut summary = json!({"status":"accepted","receipt_id":verified.receipt_id,
            "theorem_hit":report["cache_hit"],"fact_hits":report["fact_hits"],
            "solver_run_us":report["metrics"]["solver_run_us"]});
        // Projection failure cannot veto a certified result or feed back into it.
        match project(public, &job.attempt.id, report) {
            Ok(digest) => summary["digest"] = digest,
            Err(e) => summary["diagnostic"] = json!(e.to_string()),
        }
        Ok((verified, summary))
    }
}

pub(super) fn check_builds(approved: &Value, report: &Value) -> Result<()> {
    for fact in report["uses"].as_array().context("missing fact list")? {
        if fact["method"] != "exact_checked" {
            ensure!(
                approved["solvers"]
                    .as_array()
                    .context("invalid server policy")?
                    .iter()
                    .any(|s| s["backend"] == fact["solver"]
                        && s["contract"] == fact["contract"]
                        && s["build"] == fact["build_id"]),
                "wrong installed solver"
            );
        }
    }
    Ok(())
}

/// Only public proof locations and a bounded Lean explanation. Host stderr,
/// paths, tactic traces and the remainder of the worker report stay private.
fn lean_error(report: &Value) -> Option<Value> {
    if report["status"] != "rejected" || report["stage"] != "lean" {
        return None;
    }
    let detail = report["detail"].as_str()?;
    let mut lines = detail.lines();
    let (file, line, column, first) = lines.by_ref().find_map(|line| {
        let (pos, kind) = line.split_once(": error")?;
        // Lean emits both "error:" and "error(lean.unknownIdentifier):".
        let text = kind.strip_prefix(':').or_else(|| {
            let (tag, text) = kind.strip_prefix('(')?.split_once("):")?;
            tag.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_'))
                .then_some(text)
        })?;
        let mut fields = pos.rsplitn(3, ':');
        let col = fields.next()?.parse::<u32>().ok()?;
        let n = fields.next()?.parse::<u32>().ok()?;
        let file = fields.next()?;
        (file.ends_with(".lean")
            && (file == "Solution.lean" || file.starts_with("Proof/"))
            && file.len() <= 180
            && !file.contains("..")
            && file
                .chars()
                .all(|c| c.is_alphanumeric() || "/_-.'".contains(c)))
        .then_some((file, n, col, text))
    })?;
    let message: String = std::iter::once(first)
        .chain(lines)
        .take(10)
        .take_while(|s| {
            !s.contains(": error")
                && !s.contains(": warning")
                && !s
                    .split_whitespace()
                    .any(|part| part.starts_with('/') && part.len() > 1)
        })
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(520)
        .collect();
    Some(json!({"file":file,"line":line,"column":column,"message":message}))
}

fn project(public: &Path, id: &str, mut report: Value) -> Result<Value> {
    report[if id.starts_with('A') {
        "rift_attempt"
    } else {
        "rift_draft"
    }] = json!(id);
    let bytes = serde_json::to_vec(&report)?;
    ensure!(bytes.len() <= 16 << 20, "oversized worker response");
    fs::create_dir_all(public)?;
    crate::session::write_json(&public.join(format!("{id}.json")), &report)?;
    Ok(json!(super::digest(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projects_only_a_bounded_public_lean_error() {
        let mut report = json!({"stage":"lean","status":"rejected","detail":"private host context\nSolution.lean:4:2: error: Type mismatch\n  h\nhas type\n  Generated.Spec.Data\n/Users/private/log"});
        let error = lean_error(&report).unwrap();
        assert_eq!(
            error,
            json!({"file":"Solution.lean","line":4,"column":2,"message":"Type mismatch h has type Generated.Spec.Data"})
        );
        report["detail"] = json!(
            "Solution.lean:2:7: error(lean.unknownIdentifier): Unknown constant `List.sum_ofFn`"
        );
        assert_eq!(
            lean_error(&report).unwrap()["message"],
            "Unknown constant `List.sum_ofFn`"
        );
        report["detail"] = json!("/Users/private/Solution.lean:2:3: error: failed");
        assert!(lean_error(&report).is_none());
    }

    #[test]
    fn scope_can_only_narrow_explicit_authority() {
        let approved = json!({"native":true,"epoch":1,"domain":"local","issuers":[],"allow_numeric_oracle":false,
            "allow_stronger":true,"reuse":"authorized","solvers":[{"backend":"cp-sat","build":"pinned","contract":"integer-linear-v1"}]});
        let mut s = DraftScope {
            expected: Value::Null,
            policy: approved.clone(),
            reuse: "authorized".into(),
            prefetch: None,
        };
        s.policy["native"] = json!(false);
        s.policy["solvers"][0]["build"] = json!("installed");
        assert!(restrict(&s, &approved, "authorized").is_ok());
        assert!(restrict(&s, &approved, "only").is_err());
        for (key, value) in [
            ("domain", json!("new")),
            ("epoch", json!(9)),
            ("issuers", json!([{}])),
            ("allow_numeric_oracle", json!(true)),
            ("unknown", json!("value")),
            ("native", Value::Null),
        ] {
            let mut sub = s.clone();
            sub.policy[key] = value;
            assert!(restrict(&sub, &approved, "authorized").is_err());
        }
        s.policy["solvers"][0]["build"] = json!("other");
        assert!(restrict(&s, &approved, "authorized").is_err());
    }
}
