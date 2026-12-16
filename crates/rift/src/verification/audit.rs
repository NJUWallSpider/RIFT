//! Portable mathematical records. No transcript, agent workspace, issuer key,
//! private cache or active solver state is part of the review directory.
use super::{Engine, Job, Mode, compare, file_id, offline, read, receipt};
use crate::session::{self, Manifest, SessionPaths};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId, SCHEMA_VERSION,
    controller::Controller,
    event::{Event, EventEnvelope},
    miplib::{SolutionChecker, VerificationResult},
    proof::{Attempt, Basis},
    result::SolveResult,
    state::{SessionPhase, TerminationReason as Reason},
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{BufRead, BufReader, BufWriter, Write},
    path::{Component, Path, PathBuf},
};

fn confined(root: &Path, relative: impl AsRef<Path>) -> Result<PathBuf> {
    let mut path = root.to_owned();
    for component in relative.as_ref().components() {
        ensure!(
            matches!(component, Component::Normal(_)),
            "invalid review path"
        );
        path.push(component);
        ensure!(
            !path.symlink_metadata()?.is_symlink(),
            "link in review path"
        );
    }
    Ok(path)
}

fn entries(root: &Path, mut consume: impl FnMut(EventEnvelope) -> Result<()>) -> Result<()> {
    let reader = BufReader::new(File::open(confined(root, "events.jsonl")?)?);
    for line in reader.split(b'\n') {
        let line = line?;
        ensure!(line.len() <= 64 << 20, "oversized record");
        consume(serde_json::from_slice(&line).context("invalid journal event")?)?;
    }
    Ok(())
}

fn copy(original: &Path, out: &Path, path: impl AsRef<Path>) -> Result<()> {
    let src = confined(original, &path)?;
    let dst = out.join(path);
    if src.is_dir() {
        fs::create_dir_all(&dst)?;
        for e in fs::read_dir(&src)? {
            let entry = e?;
            copy(original, out, entry.path().strip_prefix(original)?)?;
        }
    } else {
        ensure!(src.is_file(), "unexpected artifact");
        fs::create_dir_all(dst.parent().unwrap())?;
        // Host-owned files have reached their final, immutable names by now.
        if fs::hard_link(&src, &dst).is_err() {
            fs::copy(&src, &dst)?;
        }
        File::open(&dst)?.sync_all()?;
    }
    Ok(())
}

pub fn export(paths: &SessionPaths, result: &SolveResult) -> Result<()> {
    let root = &paths.root;
    let tmp = tempfile::Builder::new()
        .prefix(".review-")
        .tempdir_in(root)?;
    let out = tmp.path();
    let mut manifest: Manifest = serde_json::from_value(read(&root.join("manifest.json"))?)?;
    manifest.adaptive = None;
    manifest.observer = None;
    session::write_json(&out.join("manifest.json"), &manifest)?;
    let mut public = result.clone();
    for lane in [&mut public.baseline, &mut public.adaptive] {
        if let Some(exit) = &mut lane.native_exit {
            exit.detail = None;
        }
    }
    let mut journal = BufWriter::new(File::create_new(out.join("events.jsonl"))?);
    let anchor = result.proof.goal.as_ref().and_then(|g| g.anchor);
    let mut witnesses = BTreeSet::new();
    entries(root, |mut e| {
        match &mut e.event {
            Event::ProofChecked { diagnostic, .. } | Event::ProofExited { detail: diagnostic } => {
                *diagnostic = None
            }
            Event::ObserverReport { text, source } => {
                text.clear();
                source.clear();
            }
            Event::LaneExited { exit, .. } => exit.detail = None,
            Event::SolutionVerified {
                claim_id,
                result: VerificationResult::Checked { solution, .. },
                ..
            } if Some(*claim_id) == anchor => {
                witnesses.insert(solution.artifact_id.to_string());
            }
            Event::SolutionVerified {
                result: VerificationResult::Rejected { error },
                ..
            } => {
                *error = rift_core::miplib::VerificationError::Interrupted;
            }
            _ => {}
        }
        serde_json::to_writer(&mut journal, &e)?;
        writeln!(journal)?;
        Ok(())
    })?;
    journal.flush()?;
    journal.get_ref().sync_all()?;
    let model = paths.model();
    copy(root, out, model.strip_prefix(root)?)?;
    copy(root, out, "input/model.meta.json")?;
    if let Some(path) = &result.solution_artifact {
        copy(root, out, path)?;
    }
    for id in witnesses {
        copy(root, out, format!("artifacts/solutions/{id}.sol"))?;
    }
    if let Some(r) = &result.proof.evidence {
        let dir = Path::new(&r.receipt).parent().context("receipt path")?;
        for name in ["inputs.json", "policy.json", "claim.json", "receipt.json"] {
            copy(root, out, dir.join(name))?;
        }
        copy(root, out, &r.bundle)?;
    }
    session::write_json(&out.join("result.json"), &public)?;
    File::open(out)?.sync_all()?;
    fs::rename(out, root.join("review"))?;
    File::open(root)?.sync_all()?;
    Ok(())
}

fn replay_record(root: &Path, model: &Path, result: &SolveResult) -> Result<Manifest> {
    let manifest: Manifest = serde_json::from_value(read(&confined(root, "manifest.json")?)?)?;
    ensure!(
        manifest.schema_version == SCHEMA_VERSION
            && result.schema_version == SCHEMA_VERSION
            && manifest.session_id == result.session_id
            && manifest.controller.model_id == result.model_id
            && file_id(model)? == result.model_id,
        "model, schema or session mismatch"
    );
    let mut controller = Controller::new(manifest.session_id, manifest.controller.clone())?;
    if let Some(text) = &manifest.relative_gap_decimal {
        controller.set_gap_decimal(text)?;
    }
    if let Some(policy) = &manifest.proof_policy {
        controller.set_proof_policy(ArtifactId::of(&serde_json::to_vec(policy)?))?;
    }
    let checker = SolutionChecker::new(model)?;
    ensure!(
        checker.inspect(|| false)?.objective_sense == result.objective_sense,
        "wrong objective sense"
    );
    let anchor = result.proof.goal.as_ref().and_then(|g| g.anchor);
    let mut checked_anchor = false;
    let mut checked_final = false;
    entries(root, |e| {
        if let Event::SolutionVerified {
            claim_id,
            result:
                VerificationResult::Checked {
                    solution,
                    exact_objective,
                    strict,
                },
            ..
        } = &e.event
        {
            let final_point = Some(solution.artifact_id) == result.solution_hash;
            if Some(*claim_id) == anchor || (final_point && !checked_final) {
                let relative = if final_point {
                    "artifacts/solutions/best.sol".to_owned()
                } else {
                    format!("artifacts/solutions/{}.sol", solution.artifact_id)
                };
                let sol = confined(root, relative)?;
                ensure!(
                    file_id(&sol)?.0 == solution.artifact_id.0,
                    "witness digest mismatch"
                );
                let check = checker.check(&sol, || false)?;
                ensure!(
                    check.quality == solution.quality
                        && check.exact_objective == *exact_objective
                        && check.strict == *strict
                        && solution.model_id == result.model_id,
                    "Checker result changed"
                );
                checked_anchor |= Some(*claim_id) == anchor;
                checked_final |= final_point;
            }
        }
        controller.apply(e)?;
        Ok(())
    })?;
    ensure!(
        controller.snapshot().phase == SessionPhase::Finished
            && (anchor.is_none() || checked_anchor)
            && (result.solution_hash.is_none() || checked_final),
        "missing finalization or checked witness"
    );
    let mut replayed = controller.result().context("missing terminal decision")?;
    replayed.baseline.backend = Some(manifest.baseline.name.clone());
    ensure!(
        &replayed == result,
        "result differs from the replayed controller decision"
    );
    Ok(manifest)
}

async fn proof(
    root: &Path,
    model: &Path,
    result: &SolveResult,
    engine: &Engine,
    out: &Path,
) -> Result<()> {
    let r = result.proof.evidence.as_ref().context("missing receipt")?;
    let goal = result.proof.goal.as_ref().context("missing goal")?;
    ensure!(
        r.attempt.goal == goal.id
            && goal.model_id == result.model_id
            && goal.session_id == result.session_id
            && result.proof.requested == goal.requested
            && result.termination.receipt_id.as_ref() == Some(&r.receipt_id),
        "receipt has wrong identity"
    );
    let bundle = confined(root, &r.bundle)?;
    let path = confined(root, &r.receipt)?;
    let dir = path.parent().context("invalid receipt path")?;
    let mut job = Job {
        model: model.canonicalize()?,
        id: result.model_id,
        sense: result.objective_sense,
        requested: goal.requested.clone(),
        attempt: r.attempt.clone(),
    };
    let saved = receipt::archived(dir, &job, &engine.doctor["kernel"]["toolchain_id"])?;
    ensure!(&saved == r, "stored receipt or bundle changed");
    job.attempt = Attempt {
        id: "replay".into(),
        ..job.attempt
    };
    let checked = engine
        .verify(&job, out, Mode::Replay(&bundle, &r.policy))
        .await?;
    compare(r, &checked)?;
    for name in ["inputs.json", "policy.json", "claim.json"] {
        ensure!(
            read(&dir.join(name))? == read(&out.join("proof/replay").join(name))?,
            "independent {name} mismatch"
        );
    }
    if result.status != Reason::Inconsistent {
        ensure!(
            checked.proved == result.exact.dual
                && (result.status == Reason::Infeasible) == checked.proved.is_none(),
            "wrong final claim"
        );
    }
    println!(
        "VERIFT replay accepted ({}) for status {:?}",
        checked.level, result.status
    );
    Ok(())
}

pub async fn replay(run: &Path, model: &Path) -> Result<()> {
    let root = run.canonicalize()?;
    let result: SolveResult = serde_json::from_value(read(&confined(&root, "result.json")?)?)?;
    let manifest = replay_record(&root, model, &result)?;
    match result.termination.basis {
        Basis::Verift => {
            let fresh = crate::verification::private_temp()?;
            let engine = offline(&fresh.path().join("private"))?;
            ensure!(
                manifest.proof_policy.as_ref() == Some(&engine.policy_manifest()),
                "independent verification policy or installed build differs"
            );
            proof(&root, model, &result, &engine, fresh.path()).await?;
        }
        Basis::Baseline => println!(
            "Baseline decision and available witness checked. The native solver's global conclusion remains trusted."
        ),
        Basis::Stop => println!("Stopped run. No certified conclusion."),
    }
    Ok(())
}
