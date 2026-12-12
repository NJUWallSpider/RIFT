mod command;
mod compact;
mod compact_run;
mod exact;
mod gfd;
pub(crate) mod service;
pub(crate) mod verifier;
pub(crate) mod witness;

pub use command::run;

use crate::runtime::EventSink;
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId, ModelId,
    event::Event,
    miplib::{self, VerificationError},
    proof::{ProofBinding, ProofResult, ProofStatus},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use verifier::{LeanVerifier, Verdict};

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ProofTask {
    #[serde(flatten)]
    pub binding: ProofBinding,
    pub model_path: PathBuf,
    pub original_model_path: PathBuf,
    pub target_path: PathBuf,
    pub target_hash: ArtifactId,
    pub archived_evidence_path: PathBuf,
    pub evidence_hash: ArtifactId,
    pub adaptive_workspace: PathBuf,
    pub adaptive_transcript: PathBuf,
}

#[derive(Clone)]
struct Inputs {
    original_model: PathBuf,
    adaptive_workspace: PathBuf,
    adaptive_transcript: PathBuf,
}

fn hash_file(path: &Path, mut interrupted: impl FnMut() -> bool) -> Result<blake3::Hash> {
    let mut file = open_regular(path)?;
    let mut hash = blake3::Hasher::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        ensure!(!interrupted(), "hashing interrupted");
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hash.finalize());
        }
        hash.update(&buffer[..n]);
    }
}

fn open_regular(path: &Path) -> Result<File> {
    use rustix::fs::{Mode, OFlags, open};
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .with_context(|| format!("open {}", path.display()))?,
    );
    ensure!(
        file.metadata()?.is_file(),
        "expected a regular file at {}",
        path.display()
    );
    Ok(file)
}

fn target(
    binding: ProofBinding,
    model: &Path,
    mut interrupted: impl FnMut() -> bool,
) -> Result<(miplib::ExactModel, String)> {
    ensure!(
        binding.task_id == ProofBinding::task_id(binding.session_id, binding.claim_id),
        "proof task ID does not match its session and claim"
    );
    ensure!(
        ModelId(hash_file(model, &mut interrupted)?) == binding.model_hash,
        "original model hash does not match the proof task"
    );
    let exact = miplib::read_exact_model(model, &mut interrupted)?;
    ensure!(
        exact.sense == binding.objective_sense,
        "objective direction does not match the original model"
    );
    // Hash again to catch a change during export when verifying a standalone task.
    ensure!(
        ModelId(hash_file(model, &mut interrupted)?) == binding.model_hash,
        "original model changed during exact export"
    );
    let target = exact::lean_target(&exact, binding.canonical_bound)?;
    Ok((exact, target))
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = NamedTempFile::new_in(path.parent().context("proof archive parent")?)?;
    file.write_all(bytes)?;
    file.as_file().sync_data()?;
    file.persist_noclobber(path)?;
    Ok(())
}

fn error_result(binding: ProofBinding, error: anyhow::Error) -> ProofResult {
    use ProofStatus as Status;
    let status = if matches!(
        error.downcast_ref::<VerificationError>(),
        Some(VerificationError::ExactModelUnsupported { .. })
    ) {
        Status::Unknown
    } else {
        Status::Error
    };
    ProofResult::new(binding, status, Some(format!("{error:#}")))
}

fn stopped(
    binding: ProofBinding,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Option<ProofResult> {
    if cancel.is_cancelled() {
        Some(ProofResult::new(
            binding,
            ProofStatus::Cancelled,
            Some("proof task was cancelled".into()),
        ))
    } else if Instant::now() >= deadline {
        Some(ProofResult::new(
            binding,
            ProofStatus::Unknown,
            Some("proof task timed out".into()),
        ))
    } else {
        None
    }
}

async fn verify_candidate(
    verifier: &LeanVerifier,
    task: &ProofTask,
    target_source: &str,
    candidate: &[u8],
    deadline: Instant,
    cancel: &CancellationToken,
) -> ProofResult {
    let start = Instant::now();
    let binding = task.binding;
    let check = async {
        let path = task.original_model_path.clone();
        let cancel = cancel.clone();
        let model_hash = tokio::task::spawn_blocking(move || {
            hash_file(&path, || {
                cancel.is_cancelled() || Instant::now() >= deadline
            })
        })
        .await??;
        ensure!(
            ModelId(model_hash) == binding.model_hash,
            "original model hash changed before verification"
        );
        ensure!(
            ArtifactId::of(target_source.as_bytes()) == task.target_hash,
            "protected target hash mismatch"
        );
        let verdict = verifier
            .verify(
                target_source,
                candidate,
                deadline.saturating_duration_since(Instant::now()),
            )
            .await?;
        Ok::<_, anyhow::Error>(match verdict {
            Verdict::Verified => ProofResult::new(binding, ProofStatus::Verified, None),
            Verdict::Disproved => ProofResult::new(binding, ProofStatus::Disproved, None),
            Verdict::Unknown(detail) => {
                ProofResult::new(binding, ProofStatus::Unknown, Some(detail))
            }
        })
    };
    let mut result = tokio::select! {
        biased;
        _ = cancel.cancelled() => stopped(binding, deadline, cancel).expect("cancelled"),
        _ = tokio::time::sleep_until(deadline) => stopped(binding, deadline, cancel).expect("deadline"),
        checked = check => checked.unwrap_or_else(|error| error_result(binding, error)),
    };
    result.verification_ms = start.elapsed().as_millis() as u64;
    result.target_hash = Some(task.target_hash);
    result.proof_hash = Some(ArtifactId::of(candidate));
    result
}

async fn publish(sink: Option<&EventSink>, event: Event) {
    if let Some(sink) = sink {
        let _ = sink.event(event).await;
    }
}
