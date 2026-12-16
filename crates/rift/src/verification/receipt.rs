use super::{Job, read};
use anyhow::{Context, Result, ensure};
use rift_core::{
    bounds::ObjectiveSense,
    exact::{normalize, rational},
    proof::Receipt,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

fn field<'a>(r: &'a Value, k: &str) -> Result<&'a str> {
    r[k].as_str()
        .with_context(|| format!("missing receipt field {k}"))
}
fn id<'a>(r: &'a Value, k: &str) -> Result<&'a str> {
    let s = field(r, k)?;
    ensure!(
        s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid {k}"
    );
    Ok(s)
}

pub fn validate(dir: &Path, job: &Job, toolchain: &Value, replay: bool) -> Result<Receipt> {
    inspect(dir, job, toolchain, replay, false)
}

pub fn archived(dir: &Path, job: &Job, toolchain: &Value) -> Result<Receipt> {
    inspect(dir, job, toolchain, false, true)
}

fn inspect(
    dir: &Path,
    job: &Job,
    toolchain: &Value,
    replay: bool,
    portable: bool,
) -> Result<Receipt> {
    let r = read(&dir.join("receipt.json"))?;
    let policy = read(&dir.join("policy.json"))?;
    let claim = read(&dir.join("claim.json"))?;
    let inputs = read(&dir.join("inputs.json"))?;
    ensure!(
        r["format"] == "verift-receipt-v3"
            && r["status"] == "accepted"
            && r["binding_status"] == "matched"
            && r["pending"] == json!([])
            && r["validation"]["comparator_exit"] == 0
            && r["validation"]["status"] == "passed"
            && r["validation"]["network"] == false
            && matches!(
                r["validation"]["sandbox"].as_str(),
                Some("linux-bubblewrap" | "macos-seatbelt")
            )
            && r["validation"]["permitted_axioms"]
                == json!(["propext", "Quot.sound", "Classical.choice"]),
        "incomplete VERIFT validation"
    );
    ensure!(
        r["replay"] == replay
            && (!replay
                || (r["cache_hit"] == false
                    && r["reuse"] == "none"
                    && r["evidence_reuse"] == "off")),
        "unexpected receipt reuse"
    );
    for k in [
        "policy_id",
        "binding_id",
        "statement_id",
        "proof_id",
        "snapshot_id",
        "toolchain_id",
        "receipt_id",
    ] {
        id(&r, k)?;
    }
    ensure!(
        r["policy"] == policy && &r["toolchain_id"] == toolchain,
        "policy or toolchain mismatch"
    );
    let source = &r["source"];
    let sense = if job.sense == ObjectiveSense::Minimize {
        "min"
    } else {
        "max"
    };
    ensure!(
        r.get("target") == Some(&Value::Null)
            && inputs.get("target") == Some(&Value::Null)
            && source["original_sense"] == sense
            && r["source_options"] == inputs["source"]["options"],
        "source profile or sense mismatch"
    );
    for key in ["file_sha256", "raw_sha256", "model_sha256"] {
        if key == "file_sha256"
            && job.model.extension().is_none_or(|e| e != "gz")
            && inputs["source"][key].is_null()
        {
            ensure!(
                id(source, key)? == id(&inputs["source"], "raw_sha256")?,
                "uncompressed input mismatch"
            );
            continue;
        }
        ensure!(
            id(source, key)? == id(&inputs["source"], key)?,
            "source mismatch: {key}"
        );
    }
    let proved = if let Some(t) = &job.requested {
        let b = field(&r["claim"], "bound")?;
        ensure!(
            r["claim"] == json!({"kind":"DUAL_BOUND","model":"source","bound":b}),
            "wrong claim"
        );
        let bound = normalize(job.sense, rational(b).context("invalid proved bound")?);
        ensure!(
            bound >= normalize(job.sense, rational(t).context("invalid goal")?),
            "weaker bound"
        );
        ensure!(
            r["normalized_goal"]
                == json!({"claim":r["claim"],"sense":sense,"bound":bound.to_string()}),
            "wrong normalized bound"
        );
        Some(b.to_owned())
    } else {
        ensure!(
            r["claim"] == json!({"kind":"INFEASIBLE","model":"source"})
                && r["normalized_goal"] == json!({"claim":claim,"sense":sense,"bound":null}),
            "wrong infeasibility claim"
        );
        None
    };
    if r["claim"] != claim {
        ensure!(
            proved.is_some()
                && policy["allow_stronger"] == true
                && r["transfer"]
                    == json!({"rule":"normalized_bound_monotonicity","requested":claim,"proved":r["claim"]}),
            "invalid transfer"
        );
    } else {
        ensure!(
            r.get("transfer") == Some(&Value::Null),
            "unexpected transfer"
        )
    }
    let trust = &r["trust"];
    let native = trust["native"]
        .as_array()
        .context("missing native dependencies")?;
    ensure!(
        native.is_empty()
            || (policy["native"] == true && native.iter().all(|n| n["result"] == true)),
        "unauthorized native dependency"
    );
    let mut contracts = BTreeSet::new();
    for fact in r["uses"].as_array().context("missing dependencies")? {
        ensure!(fact["binding_id"] == r["binding_id"], "wrong fact binding");
        if fact["method"] == "exact_checked" {
            continue;
        }
        let contract = field(fact, "contract")?;
        ensure!(
            policy["solvers"]
                .as_array()
                .context("solver policy")?
                .iter()
                .any(|s| s["contract"] == contract
                    && s["backend"] == fact["solver"]
                    && (s["build"] == fact["build_id"]
                        || s["build"] == fact["build"]
                        || (job.attempt.goal == 0 && s["build"] == "installed"))),
            "unapproved solver build or contract"
        );
        ensure!(
            (fact["solver"] == "cp-sat"
                && matches!(contract, "integer-linear-v1" | "cp-sat-global-v1"))
                || (contract == "highs-global-v1" && policy["allow_numeric_oracle"] == true),
            "unapproved contract"
        );
        contracts.insert(contract);
    }
    let level = if !contracts.is_empty() {
        "SOLVER"
    } else if !native.is_empty() {
        "NATIVE"
    } else {
        "KERNEL"
    };
    ensure!(
        trust["level"] == level && trust["solver_contracts"] == json!(contracts),
        "inconsistent trust level"
    );
    let (bundle_path, digest) = if replay {
        (String::new(), String::new())
    } else {
        let bundle = Path::new(field(&r, "bundle")?);
        // The original absolute producer path is not authoritative on another host.
        let local;
        let bundle = if portable {
            local = dir.join(bundle.file_name().context("missing bundle name")?);
            &local
        } else {
            bundle
        };
        ensure!(
            bundle.symlink_metadata()?.is_dir()
                && bundle.canonicalize()?.parent() == Some(dir.canonicalize()?.as_path()),
            "invalid bundle path"
        );
        let digest = super::snapshot::tree_hash(bundle)?;
        (
            bundle.file_name().unwrap().to_string_lossy().into_owned(),
            digest,
        )
    };
    let prefix = format!("proof/{}", job.attempt.id);
    for path in [
        dir.join("receipt.json"),
        dir.join("policy.json"),
        dir.join("inputs.json"),
        dir.join("claim.json"),
    ] {
        fs::File::open(path)?.sync_all()?;
    }
    Ok(Receipt {
        attempt: job.attempt.clone(),
        receipt_id: id(&r, "receipt_id")?.into(),
        proved,
        level: level.into(),
        receipt: format!("{prefix}/receipt.json"),
        bundle: format!("{prefix}/{bundle_path}"),
        policy,
        toolchain: json!({"toolchain_id":toolchain,"policy_id":r["policy_id"],"binding_id":r["binding_id"],"proof_id":r["proof_id"],"statement_id":r["statement_id"],"bundle_blake3":digest,"receipt_blake3":super::file_id(&dir.join("receipt.json"))?}),
        dependencies: json!({"trust":trust,"uses":r["uses"],"fact_hits":r["fact_hits"],"theorem_hit":r["cache_hit"],"solver_run_us":r["metrics"]["solver_run_us"]}),
    })
}
