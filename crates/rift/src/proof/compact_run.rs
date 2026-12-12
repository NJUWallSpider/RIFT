use super::{
    ProofTask,
    command::{output_directory, proof_exit_code, regenerate_saved_target},
    gfd, hash_file, open_regular,
    service::standalone_resources,
    verifier::{LeanVerifier, Verdict},
    write_file,
};
use crate::{
    agent::proof::{Attempt, ProofAgent, ProofSandbox, Submission},
    bootstrap,
    config::ProofSettings,
    session,
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId, ModelId, SessionId,
    bounds::{Finite, ObjectiveSense},
    proof::ProofStatus,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(super) struct Options {
    pub task: PathBuf,
    pub output: PathBuf,
    pub candidate: Option<PathBuf>,
    pub prepare_only: bool,
    pub warm_bound: Option<f64>,
    pub yes: bool,
}

pub(super) async fn run(
    options: Options,
    settings: ProofSettings,
    verifier: LeanVerifier,
    cancel: &CancellationToken,
) -> Result<u8> {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(settings.task_seconds);
    let remaining = || deadline.saturating_duration_since(Instant::now());
    let root = output_directory(Some(options.output))?;
    let mut task: ProofTask = serde_json::from_reader(open_regular(&options.task)?)?;
    let legacy_target_hash = task.target_hash;
    let stop = cancel.clone();
    let (previous, plan) = tokio::task::spawn_blocking(move || {
        let (exact, _) = regenerate_saved_target(&task, deadline, &stop)?;
        let plan = gfd::render(&exact, task.binding.model_hash)?;
        Ok::<_, anyhow::Error>((task, plan))
    })
    .await??;
    task = previous;
    let model_prepare_ms = start.elapsed().as_millis() as u64;
    let source = gfd::claim(&plan, task.binding.canonical_bound)?;
    task.target_hash = ArtifactId::of(source.as_bytes());
    let directory = root.join("tasks").join(task.binding.task_id.to_string());
    fs::create_dir_all(&directory)?;
    task.target_path = directory.join("RIFTTarget.lean");
    write_file(&task.target_path, source.as_bytes())?;
    session::write_json(&directory.join("task.json"), &task)?;
    session::write_json(&directory.join("model-summary.json"), &plan.hint)?;
    write_file(
        &root.join(format!("{}.lean", plan.module)),
        plan.source.as_bytes(),
    )?;

    let mut report = json!({
        "claim_id": task.binding.claim_id,
        "task_id": task.binding.task_id,
        "session_id": task.binding.session_id,
        "model_hash": task.binding.model_hash,
        "legacy_target_hash": legacy_target_hash,
        "target_hash": task.target_hash,
        "target_bytes": source.len(),
        "slice_bytes": serde_json::to_vec(&plan.hint)?.len(),
        "model_preparation_ms": model_prepare_ms,
        "model_summary": plan.hint,
    });
    let compiled = tokio::select! {
        _ = cancel.cancelled() => return finish(report, &root, start, "cancelled", 130),
        result = verifier.compile_shared(&plan.module, &plan.source, remaining()) => result,
    };
    let compiled = match compiled {
        Ok(compiled) => compiled,
        Err(error) => {
            report["failure_stage"] = json!("shared_model_compile");
            report["detail"] = json!(format!("{error:#}"));
            return finish(report, &root, start, "error", 2);
        }
    };
    fs::copy(
        &compiled.artifact,
        root.join(format!("{}.olean", plan.module)),
    )?;
    report["shared_model"] = serde_json::to_value(compiled)?;

    if options.prepare_only {
        let (compile_ms, olean_bytes) = verifier.compile_claim_root(&source, remaining()).await?;
        report["claim_compile_ms"] = json!(compile_ms);
        report["claim_olean_bytes"] = json!(olean_bytes);
        if let Some(bound) = options.warm_bound {
            let bound = Finite::try_from(match task.binding.objective_sense {
                ObjectiveSense::Minimize => bound,
                ObjectiveSense::Maximize => -bound,
            })?;
            let warm = verifier
                .compile_shared(&plan.module, &plan.source, remaining())
                .await?;
            let root_source = gfd::claim(&plan, bound)?;
            write_file(&root.join("WarmProbe.lean"), root_source.as_bytes())?;
            let (compile_ms, olean_bytes) = verifier
                .compile_claim_root(&root_source, remaining())
                .await?;
            report["warm_probe"] = json!({
                "canonical_bound": bound,
                "target_hash": ArtifactId::of(root_source.as_bytes()),
                "target_bytes": root_source.len(),
                "claim_compile_ms": compile_ms,
                "claim_olean_bytes": olean_bytes,
                "shared_model": warm,
            });
        }
        return finish(report, &root, start, "prepared", 0);
    }

    let candidate = if let Some(path) = options.candidate {
        let mut bytes = Vec::new();
        open_regular(&path)?
            .take(256 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 256 * 1024, "candidate exceeds 256 KiB");
        bytes
    } else {
        let install = bootstrap::codex(options.yes).await?;
        install.require_login(false).await?;
        let evidence = task.archived_evidence_path.canonicalize()?;
        ensure!(
            ArtifactId(hash_file(&evidence, || cancel.is_cancelled()
                || Instant::now() >= deadline)?)
                == task.evidence_hash,
            "archived evidence hash mismatch"
        );
        let sandbox = ProofSandbox {
            root: root.clone(),
            adaptive_workspace: task.adaptive_workspace.clone(),
            adaptive_transcript: task.adaptive_transcript.clone(),
            evidence_root: evidence
                .parent()
                .context("locate evidence directory")?
                .to_owned(),
            lean: verifier.lean().to_owned(),
            lean_path: verifier.lean_path().to_vec(),
        };
        let resources = standalone_resources(SessionId(Uuid::new_v4()), &settings);
        let mut agent = tokio::time::timeout_at(
            deadline,
            ProofAgent::start(
                &install,
                &resources,
                sandbox,
                settings.model.as_deref(),
                &settings.effort,
                settings.cpus,
                cancel,
            ),
        )
        .await
        .context("Proof Agent startup timed out")??;
        let mut instruction = serde_json::to_value(&task)?;
        instruction["exact_model_query"] = report["model_summary"].clone();
        let before = Instant::now();
        let attempt = agent
            .attempt(
                &instruction,
                task.binding.task_id,
                deadline,
                cancel,
                Submission::CompactLean,
            )
            .await;
        report["proof_generation_ms"] = json!(before.elapsed().as_millis() as u64);
        agent.stop().await;
        match attempt? {
            Attempt::Candidate(bytes) => bytes,
            Attempt::Cancelled => return finish(report, &root, start, "cancelled", 130),
            Attempt::Unknown => {
                report["failure_stage"] = json!(if Instant::now() >= deadline {
                    "generation_timeout"
                } else {
                    "no_candidate"
                });
                return finish(report, &root, start, "unknown", 3);
            }
            Attempt::Witness(_) => anyhow::bail!("compact targets submit a Lean term"),
        }
    };
    write_file(&directory.join("Candidate.lean"), &candidate)?;
    report["proof_hash"] = json!(ArtifactId::of(&candidate));
    ensure!(
        ModelId(hash_file(&task.original_model_path, || cancel
            .is_cancelled()
            || Instant::now() >= deadline)?)
            == task.binding.model_hash,
        "original model hash changed before compact verification"
    );
    let before = Instant::now();
    let (verdict, timing) = tokio::select! {
        _ = cancel.cancelled() => return finish(report, &root, start, "cancelled", 130),
        result = verifier.verify_timed(&source, &candidate, remaining(), Some(&directory)) => result,
    };
    report["verification_ms"] = json!(before.elapsed().as_millis() as u64);
    report["lean"] = serde_json::to_value(timing)?;
    let (status, code) = match verdict {
        Ok(Verdict::Verified) => ("verified", ProofStatus::Verified),
        Ok(Verdict::Disproved) => ("disproved", ProofStatus::Disproved),
        Ok(Verdict::Unknown(detail)) => {
            report["failure_stage"] = json!("verification");
            report["detail"] = json!(detail);
            ("unknown", ProofStatus::Unknown)
        }
        Err(error) => {
            report["failure_stage"] = json!("verification");
            report["detail"] = json!(format!("{error:#}"));
            ("error", ProofStatus::Error)
        }
    };
    finish(report, &root, start, status, proof_exit_code(code))
}

fn finish(mut report: Value, root: &Path, started: Instant, status: &str, code: u8) -> Result<u8> {
    report["status"] = json!(status);
    report["task_ms"] = json!(started.elapsed().as_millis() as u64);
    session::write_json(&root.join("result.json"), &report)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(code)
}
