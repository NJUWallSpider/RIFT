//! A managed draft is a full VERIFT check with zero decision authority.
//! The caller can narrow policy, never replace pins, libraries or state.
use super::{Engine, Job, read, receipt};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{exact::rational, protocol::DraftScope};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn restrict(scope: &DraftScope, approved: &Value, reuse: &str) -> Result<()> {
    let p = &scope.policy;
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
        matches!(p["reuse"].as_str(), Some("authorized" | "off" | "only"))
            && matches!(scope.reuse.as_str(), "authorized" | "off" | "only")
            && (reuse == "authorized" || scope.reuse == reuse),
        "unapproved reuse mode"
    );
    let solvers = p["solvers"].as_array().context("expected solver list")?;
    ensure!(solvers.len() <= 2, "too many solver authorizations");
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

impl Engine {
    pub async fn managed_draft(
        &self,
        mut job: Job,
        path: &Path,
        scope: &DraftScope,
        public: &Path,
    ) -> Result<Value> {
        ensure!(
            job.attempt.goal == 0,
            "a draft cannot target a Controller goal"
        );
        job.requested = match scope.expected["kind"].as_str() {
            Some("DUAL_BOUND") => Some(
                rational(scope.expected["bound"].as_str().context("missing bound")?)
                    .context("not an exact dual bound")?
                    .to_string(),
            ),
            Some("INFEASIBLE") => None,
            _ => bail!("unsupported verification request"),
        };
        let dir = path.join("managed");
        fs::create_dir(&dir)?;
        self.pins(&job, &dir, Some(path)).await?;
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
        let outcome = self.execute(cmd, &dir, "verift").await;
        let mut report = read(&dir.join("receipt.json"))?;
        if let Err(e) = outcome {
            if report["status"] == "rejected" {
                return Ok(json!({"status":"rejected","diagnostic":format!("{e:#}"),"draft":true}));
            }
            return Err(e);
        }
        receipt::validate(&dir, &job, &self.doctor["kernel"]["toolchain_id"], false)?;
        ensure!(report["evidence_reuse"] == scope.reuse, "wrong draft reuse");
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
        // Large receipts are returned through the read-only projection. The
        // author reconstructs its replay bundle from its own frozen snapshot.
        report
            .as_object_mut()
            .context("invalid report")?
            .remove("bundle");
        report["rift_draft"] = json!(job.attempt.id);
        let bytes = serde_json::to_vec(&report)?;
        ensure!(bytes.len() <= 16 << 20, "oversized receipt");
        fs::create_dir_all(public)?;
        crate::session::write_json(&public.join(format!("{}.json", job.attempt.id)), &report)?;
        Ok(
            json!({"status":"accepted","draft":true,"receipt_id":report["receipt_id"],
            "digest":super::digest(&bytes),"theorem_hit":report["cache_hit"],
            "fact_hits":report["fact_hits"],"solver_run_us":report["metrics"]["solver_run_us"]}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_can_only_narrow_explicit_authority() {
        let approved = json!({"native":true,"epoch":1,"domain":"local","issuers":[],"allow_numeric_oracle":false,
            "allow_stronger":true,"reuse":"authorized","solvers":[{"backend":"cp-sat","build":"pinned","contract":"integer-linear-v1"}]});
        let mut s = DraftScope {
            expected: Value::Null,
            policy: approved.clone(),
            reuse: "authorized".into(),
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
