use super::{
    ProofTask,
    compact::{WitnessModel, witness_model},
    error_result,
    exact::{CLAIM_ROOTS, lean_binary64, lean_rational},
    hash_file, open_regular, stopped,
    verifier::{LeanVerifier, SharedBuild, Verdict, VerificationTiming},
    write_file,
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId, ModelId,
    miplib::ExactModel,
    proof::{ProofResult, ProofStatus},
};
use serde::{Deserialize, Serialize};
use std::{fmt::Write as _, fs, io::Read, path::Path};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) const MAX_CERTIFICATE: usize = 4 * 1024 * 1024;
const CHUNK_SIZE: usize = 128;
const COLUMN_CHECK_GROUP: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Certificate {
    task_id: Uuid,
    model_hash: ModelId,
    target_hash: ArtifactId,
    objective: Box<str>,
    values: Vec<Box<str>>,
}

#[derive(Serialize)]
pub(super) struct WitnessAudit {
    #[serde(flatten)]
    pub result: ProofResult,
    pub check_kind: &'static str,
    pub certified_objective: Option<String>,
    pub certificate_bytes: usize,
    pub certificate_target_hash: Option<ArtifactId>,
    pub columns: usize,
    pub rows: usize,
    pub model_preparation_ms: u64,
    pub packed_render_ms: u64,
    pub shared_builds: Vec<SharedBuild>,
    pub lean: VerificationTiming,
    pub wall_ms: u64,
    pub failure_stage: Option<&'static str>,
}

impl WitnessAudit {
    pub fn json(&self) -> Result<serde_json::Value> {
        let mut value = serde_json::to_value(self)?;
        if self.check_kind == "feasibility" && self.result.status == ProofStatus::Verified {
            value["status"] = serde_json::json!("feasible");
        }
        Ok(value)
    }
}

pub(super) struct Evidence<'a> {
    pub task: &'a ProofTask,
    pub exact: &'a ExactModel,
    pub source: &'a str,
    pub bytes: &'a [u8],
}

pub(super) struct Run<'a> {
    pub directory: &'a Path,
    pub started: Instant,
    pub deadline: Instant,
    pub cancel: &'a CancellationToken,
}

pub(super) fn read_certificate(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(MAX_CERTIFICATE as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_CERTIFICATE,
        "witness certificate exceeds {MAX_CERTIFICATE} bytes"
    );
    Ok(bytes)
}

fn numeral(text: &str) -> Result<String> {
    ensure!(text.len() <= 16_384, "witness rational is too long");
    lean_rational(text).context("invalid exact witness rational")
}

struct WitnessTarget {
    source: String,
    proof: String,
    modules: Vec<(String, String)>,
}

fn certificate_target(
    source: &str,
    exact: &ExactModel,
    task: &ProofTask,
    certificate: &Certificate,
    feasible_only: bool,
) -> Result<WitnessTarget> {
    let model = source
        .strip_suffix(CLAIM_ROOTS)
        .context("unexpected protected target format for exact witness")?;
    let packed = if exact.matrix.indices.len() > 50_000 || exact.columns.len() > 2_048 {
        Some(witness_model(exact, task.binding.model_hash)?)
    } else {
        None
    };
    let mut target = String::from("import RIFTProof.Witness\n");
    if let Some(plan) = &packed {
        target.push_str("import RIFTProof.PackedModel\n");
        target.push_str(&plan.source);
        for (name, source) in &plan.modules {
            writeln!(
                target,
                "-- model data {name} {}",
                ArtifactId::of(source.as_bytes())
            )?;
        }
        writeln!(
            target,
            "namespace Rift.Target\nnoncomputable def model : Mip := Rift.PackedData.model\ndef bound : ℚ := {}",
            lean_binary64(task.binding.canonical_bound),
        )?;
    } else {
        target.push_str(model);
    }
    writeln!(
        target,
        "\ndef witnessObjective : ℚ := {}",
        numeral(&certificate.objective)?,
    )?;
    append_witness_data(&mut target, &certificate.values)?;
    if feasible_only {
        // Only the standalone witness command can request this specialized target.
        target.push_str(
            "\ndef Verified : Prop := ∃ x, model.Feasible x ∧ \
             model.CanonicalObjective x = (witnessObjective : ℝ)\nend Rift.Target\n",
        );
    } else {
        target.push_str(CLAIM_ROOTS);
    }
    Ok(WitnessTarget {
        source: target,
        proof: certificate_proof(feasible_only, packed.as_ref())?,
        modules: packed.map_or_else(Vec::new, |plan| plan.modules),
    })
}

fn append_witness_data(target: &mut String, values: &[Box<str>]) -> Result<()> {
    let exact = values
        .iter()
        .map(|s| numeral(s))
        .collect::<Result<Vec<_>>>()?;
    let nonzero: Vec<_> = values
        .iter()
        .enumerate()
        .filter(|(_, value)| {
            let numeral: &str = value.as_ref();
            let numerator = numeral.split_once('/').map_or(numeral, |(n, _)| n);
            !numerator
                .trim_start_matches('-')
                .bytes()
                .all(|ch| ch == b'0')
        })
        .map(|(index, _)| (index, exact[index].as_str()))
        .collect();
    write!(
        target,
        "def witnessData : PrimalWitness := ⟨{}, ",
        values.len()
    )?;
    if values.len() > CHUNK_SIZE && nonzero.len() < values.len() / 8 {
        let mut nibbles = vec![0u8; values.len().div_ceil(4)];
        for &(index, _) in &nonzero {
            nibbles[index / 4] |= 1 << (index % 4);
        }
        let mut mask = String::new();
        for digit in nibbles.into_iter().rev().skip_while(|&digit| digit == 0) {
            write!(mask, "{digit:x}")?;
        }
        if mask.is_empty() {
            mask.push('0');
        }
        write!(target, "#[], some (0x{mask}, ")?;
        append_sparse_tree(target, &nonzero)?;
        target.push_str(")⟩\n");
    } else {
        target.push_str("#[\n");
        for chunk in exact.chunks(CHUNK_SIZE) {
            writeln!(target, "  #[{}],", chunk.join(", "))?;
        }
        target.push_str("], none⟩\n");
    }
    Ok(())
}

fn append_sparse_tree(target: &mut String, points: &[(usize, &str)]) -> Result<()> {
    if points.is_empty() {
        target.push_str(".empty");
        return Ok(());
    }
    let (left, middle) = points.split_at(points.len() / 2);
    let (&(index, value), right) = middle.split_first().expect("nonempty points");
    write!(target, "(.branch {index} ({value}) ")?;
    append_sparse_tree(target, left)?;
    target.push(' ');
    append_sparse_tree(target, right)?;
    target.push(')');
    Ok(())
}

fn certificate_proof(feasible_only: bool, packed: Option<&WitnessModel>) -> Result<String> {
    let polarity = if feasible_only {
        "verified"
    } else {
        "disproved"
    };
    let theorem = if feasible_only {
        "check_sound"
    } else {
        "disproves_sound"
    };
    let below = if feasible_only {
        ""
    } else {
        " Rift.Target.bound"
    };
    let Some(packed) = packed else {
        return Ok(format!(
            "-- {polarity}\nRift.PrimalWitness.{theorem} Rift.Target.model Rift.Target.witnessData \
             Rift.Target.witnessObjective{below} (by decide +kernel)\n"
        ));
    };
    // Limit this elaborator setting to the generated witness term. Kernel replay retains
    // its independent checks, including the same byte and dependency limits.
    let mut term = format!("-- {polarity}\nset_option maxRecDepth 2048 in\nby\n");
    term.push_str(
        r#"  have shape : Rift.PrimalWitness.shapeOK Rift.Target.witnessData Rift.Target.model.columns.length = true := by
    change Rift.PrimalWitness.shapeOK Rift.Target.witnessData Rift.PackedData.columnBlocks.flatten.length = true
    rw [Rift.PrimalWitness.flatten_length]
    decide +kernel
  have columns : Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 0 Rift.Target.model.columns = true := by
"#,
    );
    column_checks(&mut term, &packed.column_starts, packed.column_count)?;
    column_suffix_checks(&mut term, &packed.column_starts, packed.column_count)?;
    term.push_str(
        r#"    change Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 0 Rift.PackedData.columnBlocks.flatten = true
    rw [Rift.PrimalWitness.checkColumnsBlocks_flatten]
    exact ct0
  have rows : Rift.Target.model.rows.all (Rift.PrimalWitness.rowOK Rift.Target.witnessData) = true := by
"#,
    );
    row_suffix_checks(&mut term, &packed.rows)?;
    term.push_str(
        r#"    change Rift.PackedData.rowBlocks.flatten.all (Rift.PrimalWitness.rowOK Rift.Target.witnessData) = true
    rw [Rift.PrimalWitness.checkRowsBlocks_flatten]
    exact rt0
"#
    );
    let strict = if feasible_only {
        ""
    } else {
        " (by decide +kernel)"
    };
    writeln!(
        term,
        "\n  exact Rift.PrimalWitness.{theorem}_of_parts Rift.Target.model Rift.Target.witnessData \
         Rift.Target.witnessObjective{below} shape columns rows (by decide +kernel){strict}"
    )?;
    Ok(term)
}

fn column_suffix_checks(term: &mut String, starts: &[usize], end: usize) -> Result<()> {
    // Preserve references to the named suffixes in the proof term sent to Wire V2.
    let columns = starts.len();
    writeln!(
        term,
        "    have ct{columns} : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData {end} Rift.PackedData.columnTail{columns} = true := by rfl"
    )?;
    for (block, start) in starts.iter().enumerate().rev() {
        let following = block + 1;
        let next = starts.get(following).copied().unwrap_or(end);
        writeln!(
            term,
            "    have ct{block} : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData {start} Rift.PackedData.columnTail{block} = true :=\n\
             \x20     Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData {start} {next} Rift.PackedData.cols{block}\n\
             \x20       (rest := Rift.PackedData.columnTail{following}) length{block} c{block} ct{following}"
        )?;
    }
    Ok(())
}

fn row_suffix_checks(term: &mut String, dense_rows: &[bool]) -> Result<()> {
    let rows = dense_rows.len();
    writeln!(
        term,
        "    have rt{rows} : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail{rows} = true := by rfl"
    )?;
    for (block, dense) in dense_rows.iter().copied().enumerate().rev() {
        let following = block + 1;
        writeln!(
            term,
            "    have rt{block} : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail{block} = true :=\n\
             \x20     Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows{block}\n\
             \x20       (rest := Rift.PackedData.rowTail{following})"
        )?;
        if dense {
            writeln!(
                term,
                "        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData\n\
                 \x20         Rift.PackedData.denseRow{block} Rift.PackedData.entries{block} rfl (by decide +kernel)) rt{following}"
            )?;
        } else {
            writeln!(term, "        (by decide +kernel) rt{following}")?;
        }
    }
    Ok(())
}

fn column_checks(term: &mut String, starts: &[usize], end: usize) -> Result<()> {
    // Bound the number of Wire V2 auxiliary declarations needed by closed column checks.
    for (group, chunk) in starts.chunks(COLUMN_CHECK_GROUP).enumerate() {
        let first = group * COLUMN_CHECK_GROUP;
        write!(term, "    obtain ⟨")?;
        for block in first..first + chunk.len() {
            write!(term, "c{block}, length{block}, ")?;
        }
        writeln!(term, "_⟩ :")?;
        for (offset, start) in chunk.iter().enumerate() {
            let block = first + offset;
            let next = starts.get(block + 1).copied().unwrap_or(end);
            writeln!(
                term,
                "      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData {start} Rift.PackedData.cols{block} = true ∧\n\
                 \x20       {start} + Rift.PackedData.cols{block}.length = {next} ∧"
            )?;
        }
        writeln!(term, "      True := by decide +kernel")?;
    }
    Ok(())
}

pub(super) async fn certify(
    verifier: &LeanVerifier,
    evidence: Evidence<'_>,
    feasible_only: bool,
    run: Run<'_>,
) -> Result<WitnessAudit> {
    let Evidence {
        task,
        exact,
        source,
        bytes,
    } = evidence;
    let Run {
        directory,
        started,
        deadline,
        cancel,
    } = run;
    let binding = task.binding;
    let mut audit = WitnessAudit {
        result: ProofResult::new(binding, ProofStatus::Pending, None),
        check_kind: if feasible_only {
            "feasibility"
        } else {
            "disproof"
        },
        certified_objective: None,
        certificate_bytes: bytes.len(),
        certificate_target_hash: None,
        columns: exact.columns.len(),
        rows: exact.rows.len(),
        model_preparation_ms: started.elapsed().as_millis() as u64,
        packed_render_ms: 0,
        shared_builds: Vec::new(),
        lean: VerificationTiming::default(),
        wall_ms: 0,
        failure_stage: Some("certificate_input"),
    };
    let checked = async {
        ensure!(bytes.len() <= MAX_CERTIFICATE, "witness certificate too large");
        let certificate: Certificate = serde_json::from_slice(bytes).context("parse witness certificate")?;
        ensure!(
            certificate.task_id == binding.task_id
                && certificate.model_hash == binding.model_hash
                && certificate.target_hash == task.target_hash
                && ArtifactId::of(source.as_bytes()) == task.target_hash,
            "witness task, model or target binding mismatch"
        );
        ensure!(
            certificate.values.len() == exact.columns.len(),
            "witness dimension mismatch: expected {} original columns",
            exact.columns.len()
        );
        let render_started = Instant::now();
        let plan = certificate_target(source, exact, task, &certificate, feasible_only)?;
        audit.packed_render_ms = render_started.elapsed().as_millis() as u64;
        let model = task.original_model_path.clone();
        let stop = cancel.clone();
        let disk_hash = tokio::task::spawn_blocking(move || {
            hash_file(&model, || stop.is_cancelled() || Instant::now() >= deadline)
        })
        .await??;
        ensure!(ModelId(disk_hash) == binding.model_hash, "frozen model changed");

        write_file(&directory.join("WitnessTarget.lean"), plan.source.as_bytes())?;
        write_file(&directory.join("WitnessProof.lean"), plan.proof.as_bytes())?;
        audit.certificate_target_hash = Some(ArtifactId::of(plan.source.as_bytes()));
        if !plan.modules.is_empty() {
            audit.failure_stage = Some("shared_model_compile");
            let assets = directory.join("WitnessModel");
            fs::create_dir(&assets)?;
            for (name, source) in &plan.modules {
                write_file(&assets.join(format!("{name}.lean")), source.as_bytes())?;
            }
            for (name, source) in &plan.modules {
                let built = tokio::select! {
                    _ = cancel.cancelled() => return Ok(ProofResult::new(binding, ProofStatus::Cancelled, Some("witness task was cancelled".into()))),
                    result = verifier.compile_shared(
                        name, source, deadline.saturating_duration_since(Instant::now()),
                    ) => result?,
                };
                fs::copy(&built.artifact, assets.join(format!("{name}.olean")))?;
                audit.shared_builds.push(built);
            }
        }
        audit.failure_stage = Some("lean");
        let before = Instant::now();
        let (verdict, timing) = tokio::select! {
            _ = cancel.cancelled() => return Ok(ProofResult::new(binding, ProofStatus::Cancelled, Some("witness task was cancelled".into()))),
            outcome = verifier.verify_timed(
                &plan.source,
                plan.proof.as_bytes(),
                deadline.saturating_duration_since(Instant::now()),
                Some(directory),
            ) => outcome,
        };
        audit.lean = timing;
        let (status, detail) = match verdict? {
            Verdict::Verified if feasible_only => (ProofStatus::Verified, None),
            Verdict::Disproved if !feasible_only => (ProofStatus::Disproved, None),
            Verdict::Unknown(detail) => (ProofStatus::Unknown, Some(detail)),
            _ => anyhow::bail!("witness verifier returned unexpected polarity"),
        };
        let mut result = ProofResult::new(binding, status, detail);
        result.verification_ms = before.elapsed().as_millis() as u64;
        if matches!(status, ProofStatus::Verified | ProofStatus::Disproved) {
            audit.certified_objective = Some(certificate.objective.into());
            audit.failure_stage = None;
        }
        Ok::<_, anyhow::Error>(result)
    }
    .await;
    audit.result = checked.unwrap_or_else(|error| {
        stopped(binding, deadline, cancel).unwrap_or_else(|| error_result(binding, error))
    });
    audit.wall_ms = started.elapsed().as_millis() as u64;
    audit.result.task_ms = Some(audit.wall_ms);
    audit.result.target_hash = Some(task.target_hash);
    audit.result.proof_hash = Some(ArtifactId::of(bytes));
    crate::session::write_json(&directory.join("witness-result.json"), &audit.json()?)?;
    Ok(audit)
}
