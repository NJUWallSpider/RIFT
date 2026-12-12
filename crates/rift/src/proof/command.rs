use super::{
    Inputs, ProofTask, error_result,
    exact::lean_target,
    hash_file, open_regular,
    service::{Engine, standalone_resources},
    stopped, target,
    verifier::LeanVerifier,
    verify_candidate, witness, write_file,
};
use crate::{
    bootstrap,
    cli::ProofCommand,
    config::{Settings, data_dir},
    session::{self, Manifest},
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    ArtifactId, ClaimId, ModelId, SessionId,
    bounds::{Finite, ObjectiveSense},
    claim::Claim,
    event::{Event, EventEnvelope, Lane},
    miplib::{self, SolutionChecker, VerificationError},
    proof::{ProofBinding, ProofClaimKind, ProofResult, ProofSemantics, ProofStatus},
};
use std::{
    fs::{self, DirBuilder, File},
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub async fn run(
    command: ProofCommand,
    project: Option<PathBuf>,
    task_seconds: Option<u64>,
    cancel: CancellationToken,
) -> Result<u8> {
    let mut settings = Settings::load()?.proof;
    if project.is_some() {
        settings.project = project;
    }
    if let Some(seconds) = task_seconds {
        settings.task_seconds = seconds;
    }
    settings.validate()?;
    if let ProofCommand::Prepare {
        model,
        bound,
        output,
        yes,
    } = command
    {
        let bound = Finite::try_from(bound)?;
        bootstrap::checker(yes).await?;
        return tokio::task::spawn_blocking(move || {
            prepare(&model, bound, output, settings.task_seconds, &cancel)
        })
        .await?;
    }
    let project = settings.project()?;
    let verifier = LeanVerifier::check_dependencies(&project).await?;
    match command {
        ProofCommand::Prepare { .. } => unreachable!("prepare does not use Lean"),
        ProofCommand::Check => {
            let fixture = tempfile::tempdir()?;
            let model = fixture.path().join("first.mps");
            fs::write(&model, include_bytes!("../../../../examples/first.mps"))?;
            rift_core::miplib::read_exact_model(&model, || cancel.is_cancelled())
                .context("check the installed Checker supports exact model export")?;
            println!("Lean verifier ready at {}", project.display());
            Ok(0)
        }
        ProofCommand::Verify {
            task,
            candidate,
            yes,
        } => {
            bootstrap::checker(yes).await?;
            let until = Instant::now() + Duration::from_secs(settings.task_seconds);
            let result = verify_saved(verifier, &task, &candidate, until, &cancel).await?;
            print_result(&result, None)
        }
        ProofCommand::Witness {
            task,
            certificate,
            feasible_only,
            output,
            yes,
        } => {
            bootstrap::checker(yes).await?;
            let started = Instant::now();
            let deadline = started + Duration::from_secs(settings.task_seconds);
            let directory = output_directory(Some(output))?;
            let archived: ProofTask = serde_json::from_reader(open_regular(&task)?)?;
            let stop = cancel.clone();
            let (archived, model, source) = tokio::task::spawn_blocking(move || {
                let (model, source) = regenerate_saved_target(&archived, deadline, &stop)?;
                Ok::<_, anyhow::Error>((archived, model, source))
            })
            .await??;
            let bytes = witness::read_certificate(&certificate)?;
            write_file(&directory.join("Witness.json"), &bytes)?;
            let audit = witness::certify(
                &verifier,
                witness::Evidence {
                    task: &archived,
                    exact: &model,
                    source: &source,
                    bytes: &bytes,
                },
                feasible_only,
                witness::Run {
                    directory: &directory,
                    started,
                    deadline,
                    cancel: &cancel,
                },
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&audit.json()?)?);
            Ok(proof_exit_code(audit.result.status))
        }
        ProofCommand::Compact {
            task,
            output,
            candidate,
            prepare_only,
            warm_bound,
            yes,
        } => {
            bootstrap::checker(yes).await?;
            super::compact_run::run(
                super::compact_run::Options {
                    task,
                    output,
                    candidate,
                    prepare_only,
                    warm_bound,
                    yes,
                },
                settings,
                verifier,
                &cancel,
            )
            .await
        }
        ProofCommand::Run {
            model,
            bound,
            adaptive_workspace,
            adaptive_transcript,
            evidence,
            output,
            yes,
        } => {
            let bound = Finite::try_from(bound)?;
            bootstrap::checker(yes).await?;
            let install = bootstrap::codex(yes).await?;
            install.require_login(false).await?;
            let root = output_directory(output)?;
            let deadline = Instant::now() + Duration::from_secs(settings.task_seconds);
            let frozen = freeze_model(&model, &root, deadline, &cancel)?;
            let model_hash = ModelId(hash_file(&frozen, || {
                cancel.is_cancelled() || Instant::now() >= deadline
            })?);
            let sense = SolutionChecker::new(&frozen)?
                .inspect(|| cancel.is_cancelled() || Instant::now() >= deadline)?
                .objective_sense;
            let session_id = SessionId(Uuid::new_v4());
            let claim_id = ClaimId(1);
            let binding = binding(
                session_id,
                claim_id,
                model_hash,
                bound,
                sense,
                settings.task_seconds,
            );
            let evidence = archive_evidence(&root, &evidence, deadline, &cancel)?;
            let inputs = Inputs {
                original_model: frozen,
                adaptive_workspace: adaptive_workspace.canonicalize()?,
                adaptive_transcript: adaptive_transcript.canonicalize()?,
            };
            let resources = standalone_resources(session_id, &settings);
            let mut engine = Engine::new(
                settings,
                verifier,
                root.clone(),
                root.join("evidence"),
                install,
                resources,
                inputs,
            )?;
            let result = engine
                .execute(binding, evidence, deadline, &cancel, None)
                .await;
            engine.stop().await;
            print_result(&result, Some(&root))
        }
        ProofCommand::Replay {
            session,
            claim_id,
            output,
            yes,
        } => {
            bootstrap::checker(yes).await?;
            let session = session.canonicalize()?;
            let manifest: Manifest =
                serde_json::from_reader(File::open(session.join("manifest.json"))?)?;
            let (value, evidence_hash) = historical_bound(&session, manifest.session_id, claim_id)?;
            let inputs = Inputs {
                original_model: ["input/model.mps", "input/model.mps.gz"]
                    .into_iter()
                    .map(|path| session.join(path))
                    .find(|path| path.is_file())
                    .context("archived original MPS is missing")?,
                adaptive_workspace: session.join("adaptive/workspace"),
                adaptive_transcript: session.join("adaptive/transcript.jsonl"),
            };
            let evidence_root = session.join("artifacts/evidence");
            let evidence = evidence_root.join(evidence_hash.to_string());
            let install = bootstrap::codex(yes).await?;
            install.require_login(false).await?;
            let root = output_directory(output)?;
            // A replay has a fresh archive and deadline, linked to the same historical claim.
            let binding = binding(
                manifest.session_id,
                claim_id,
                manifest.controller.model_id,
                value,
                manifest.controller.objective_sense,
                settings.task_seconds,
            );
            let deadline = Instant::now() + Duration::from_secs(settings.task_seconds);
            let resources = standalone_resources(SessionId(Uuid::new_v4()), &settings);
            let mut engine = Engine::new(
                settings,
                verifier,
                root.clone(),
                evidence_root,
                install,
                resources,
                inputs,
            )?;
            let result = engine
                .execute(binding, (evidence, evidence_hash), deadline, &cancel, None)
                .await;
            engine.stop().await;
            print_result(&result, Some(&root))
        }
        ProofCommand::RunTask { task, output, yes } => {
            bootstrap::checker(yes).await?;
            let archived: ProofTask = serde_json::from_reader(open_regular(&task)?)?;
            let evidence = archived.archived_evidence_path.canonicalize()?;
            let evidence_root = evidence
                .parent()
                .context("locate evidence directory")?
                .to_owned();
            let install = bootstrap::codex(yes).await?;
            install.require_login(false).await?;
            let root = output_directory(output)?;
            let deadline = Instant::now() + Duration::from_secs(settings.task_seconds);
            let binding = ProofBinding {
                deadline: settings.task_seconds * 1000,
                ..archived.binding
            };
            let inputs = Inputs {
                original_model: archived.original_model_path.canonicalize()?,
                adaptive_workspace: archived.adaptive_workspace.canonicalize()?,
                adaptive_transcript: archived.adaptive_transcript.canonicalize()?,
            };
            let resources = standalone_resources(SessionId(Uuid::new_v4()), &settings);
            let mut engine = Engine::new(
                settings,
                verifier,
                root.clone(),
                evidence_root,
                install,
                resources,
                inputs,
            )?;
            let result = engine
                .execute(
                    binding,
                    (evidence, archived.evidence_hash),
                    deadline,
                    &cancel,
                    None,
                )
                .await;
            engine.stop().await;
            print_result(&result, Some(&root))
        }
    }
}

fn prepare(
    model: &Path,
    bound: Finite,
    output: PathBuf,
    seconds: u64,
    cancel: &CancellationToken,
) -> Result<u8> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let root = output_directory(Some(output))?;
    let original_model_path = freeze_model(model, &root, deadline, cancel)?;
    let interrupted = || cancel.is_cancelled() || Instant::now() >= deadline;
    let model_hash = ModelId(hash_file(&original_model_path, interrupted)?);
    let exact = match miplib::read_exact_model(&original_model_path, interrupted) {
        Ok(exact) => exact,
        Err(error) => {
            let (status, support, exit) = match &error {
                VerificationError::ExactModelUnsupported { .. } => ("unknown", "unsupported", 3),
                VerificationError::Checker { message } if message.starts_with("MPS line ") => {
                    ("error", "invalid", 2)
                }
                VerificationError::Interrupted if cancel.is_cancelled() => {
                    ("cancelled", "unconfirmed", 130)
                }
                VerificationError::Interrupted => ("unknown", "unconfirmed", 3),
                _ => ("error", "unconfirmed", 2),
            };
            println!(
                "{}",
                serde_json::json!({"status": status, "exact_semantics_support": support,
                "model_hash": model_hash, "detail": error.to_string()})
            );
            return Ok(exit);
        }
    };
    let binding = binding(
        SessionId(Uuid::new_v4()),
        ClaimId(1),
        model_hash,
        bound,
        exact.sense,
        seconds,
    );
    let source = lean_target(&exact, binding.canonical_bound)?;
    let adaptive_workspace = root.join("workspace");
    let directory = root.join("tasks").join(binding.task_id.to_string());
    DirBuilder::new().mode(0o700).create(&adaptive_workspace)?;
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&directory)?;
    let adaptive_transcript = root.join("empty-transcript.jsonl");
    let archived_evidence_path = root.join("empty-evidence.txt");
    write_file(&adaptive_transcript, b"")?;
    write_file(&archived_evidence_path, b"")?;
    let task = ProofTask {
        binding,
        model_path: directory.join("exact-model.json"),
        original_model_path,
        target_path: directory.join("RIFTTarget.lean"),
        target_hash: ArtifactId::of(source.as_bytes()),
        archived_evidence_path,
        evidence_hash: ArtifactId::of(b""),
        adaptive_workspace,
        adaptive_transcript,
    };
    let task_path = directory.join("task.json");
    write_file(&task.target_path, source.as_bytes())?;
    session::write_json(&task.model_path, &exact)?;
    session::write_json(&task_path, &task)?;
    println!(
        "{}",
        serde_json::json!({"status": "prepared", "exact_semantics_support": "supported",
        "model_hash": model_hash, "target_hash": task.target_hash, "task_path": task_path})
    );
    Ok(0)
}

fn print_result(result: &ProofResult, root: Option<&Path>) -> Result<u8> {
    println!("{}", serde_json::to_string_pretty(result)?);
    if let Some(root) = root {
        eprintln!("Proof archive {}", root.display());
    }
    Ok(proof_exit_code(result.status))
}

pub(super) fn proof_exit_code(status: ProofStatus) -> u8 {
    match status {
        ProofStatus::Verified => 0,
        ProofStatus::Disproved => 1,
        ProofStatus::Unknown => 3,
        ProofStatus::Cancelled => 130,
        ProofStatus::Pending | ProofStatus::Error => 2,
    }
}

pub(super) fn output_directory(output: Option<PathBuf>) -> Result<PathBuf> {
    let path = match output {
        Some(path) => path,
        None => {
            let base = data_dir()?.join("proof-replays");
            DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(&base)?;
            base.join(Uuid::new_v4().to_string())
        }
    };
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .with_context(|| format!("create new proof archive {}", path.display()))?;
    Ok(path.canonicalize()?)
}

fn freeze_model(
    original: &Path,
    output: &Path,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<PathBuf> {
    // The checker recognizes compressed MPS by the bytes, independent of the name.
    let path = output.join("model.mps");
    copy_input(original, &path, deadline, cancel)?;
    Ok(path)
}

fn copy_input(
    original: &Path,
    path: &Path,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut original = BufReader::new(open_regular(original)?);
    let mut snapshot = File::create_new(path)?;
    loop {
        ensure!(
            !cancel.is_cancelled() && Instant::now() < deadline,
            "proof input preparation interrupted"
        );
        let buffer = original.fill_buf()?;
        if buffer.is_empty() {
            break;
        }
        snapshot.write_all(buffer)?;
        let len = buffer.len();
        original.consume(len);
    }
    snapshot.sync_data()?;
    Ok(())
}

fn archive_evidence(
    output: &Path,
    evidence: &Path,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<(PathBuf, ArtifactId)> {
    let directory = output.join("evidence");
    DirBuilder::new().mode(0o700).create(&directory)?;
    let path = directory.join("submitted");
    copy_input(evidence, &path, deadline, cancel)?;
    let id = ArtifactId(hash_file(&path, || {
        cancel.is_cancelled() || Instant::now() >= deadline
    })?);
    Ok((path, id))
}

fn binding(
    session_id: SessionId,
    claim_id: ClaimId,
    model_hash: ModelId,
    bound: Finite,
    objective_sense: ObjectiveSense,
    seconds: u64,
) -> ProofBinding {
    ProofBinding {
        task_id: ProofBinding::task_id(session_id, claim_id),
        session_id,
        claim_id,
        model_hash,
        claim_kind: ProofClaimKind::DualBound,
        canonical_bound: Finite::try_from(objective_sense.normalize(bound.get()))
            .expect("finite direction normalization"),
        objective_sense,
        semantics: ProofSemantics::ExactMps,
        deadline: seconds * 1000,
    }
}

fn historical_bound(session: &Path, id: SessionId, claim: ClaimId) -> Result<(Finite, ArtifactId)> {
    let journal = File::open(session.join("events.jsonl"))?;
    for line in BufReader::new(journal).lines() {
        let event: EventEnvelope = serde_json::from_str(&line?)?;
        if event.id.0 != claim.0 {
            continue;
        }
        ensure!(
            event.session_id == id,
            "event belongs to a different session"
        );
        if let Event::ClaimReceived {
            lane: Lane::Adaptive,
            claim:
                Claim::DualBound {
                    value,
                    evidence: Some(evidence),
                },
        } = event.event
        {
            return Ok((value, evidence));
        }
        break;
    }
    bail!(
        "claim {} is not an Adaptive finite dual bound with archived evidence",
        claim.0
    )
}

async fn verify_saved(
    verifier: LeanVerifier,
    task: &Path,
    candidate: &Path,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<ProofResult> {
    let task: ProofTask = serde_json::from_reader(open_regular(task)?)?;
    let binding = task.binding;
    let checked = async {
        let mut bytes = Vec::new();
        open_regular(candidate)?
            .take(256 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 256 * 1024, "candidate exceeds 256 KiB");
        let stop = cancel.clone();
        let (task, source) = tokio::task::spawn_blocking(move || {
            let (_, source) = regenerate_saved_target(&task, deadline, &stop)?;
            Ok::<_, anyhow::Error>((task, source))
        })
        .await??;
        Ok::<_, anyhow::Error>(
            verify_candidate(&verifier, &task, &source, &bytes, deadline, cancel).await,
        )
    }
    .await;
    Ok(checked.unwrap_or_else(|error| {
        stopped(binding, deadline, cancel).unwrap_or_else(|| error_result(binding, error))
    }))
}

pub(super) fn regenerate_saved_target(
    task: &ProofTask,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<(miplib::ExactModel, String)> {
    let mut interrupted = || cancel.is_cancelled() || Instant::now() >= deadline;
    let (model, source) = target(task.binding, &task.original_model_path, &mut interrupted)?;
    ensure!(
        ArtifactId::of(source.as_bytes()) == task.target_hash
            && ArtifactId(hash_file(&task.target_path, interrupted)?) == task.target_hash,
        "archived target does not match deterministic regeneration"
    );
    Ok((model, source))
}
