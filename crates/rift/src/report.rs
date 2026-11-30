use crate::{cli::Report, framing, ipc};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ClaimId,
    protocol::{PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse},
    state::SolveSnapshot,
};
use std::path::Path;
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
};

pub async fn submit(command: Report) -> Result<bool> {
    let (operation, mut artifact) = match command {
        Report::Solution { path } => {
            let artifact = open(Some(&path)).await?;
            (
                ReportOperation::PrimalSolution {
                    solution_bytes: size(&artifact),
                },
                artifact,
            )
        }
        Report::Bound { value, evidence } => {
            let artifact = open(evidence.as_deref()).await?;
            (
                ReportOperation::DualBound {
                    value: value.try_into()?,
                    evidence_bytes: size(&artifact),
                },
                artifact,
            )
        }
        Report::Infeasible { evidence } => {
            let artifact = open(evidence.as_deref()).await?;
            (
                ReportOperation::Infeasible {
                    evidence_bytes: size(&artifact),
                },
                artifact,
            )
        }
        Report::Optimal {
            solution_id,
            bound,
            evidence,
        } => {
            let artifact = open(evidence.as_deref()).await?;
            (
                ReportOperation::Optimal {
                    solution_id: ClaimId(solution_id),
                    bound: bound.try_into()?,
                    evidence_bytes: size(&artifact),
                },
                artifact,
            )
        }
        Report::Retract { claim_id } => (ReportOperation::Retract { claim_id }, None),
    };
    let (mut socket, model_id) = ipc::connect().await?;
    let request = ReportRequest {
        protocol_version: PROTOCOL_VERSION,
        request_id: uuid::Uuid::new_v4().to_string(),
        model_id,
        operation,
    };
    framing::write(&mut socket, &request).await?;
    if let Some((ref mut file, length)) = artifact {
        let sent = tokio::io::copy(&mut file.take(length), &mut socket).await?;
        ensure!(sent == length, "report file changed size during transfer");
    }
    socket.shutdown().await?;
    let response: ReportResponse = framing::read(&mut socket)
        .await?
        .context("missing report response")?;
    ensure!(
        response.request_id == request.request_id,
        "report response ID does not match"
    );
    println!("{}", serde_json::to_string(&response)?);
    Ok(response.accepted)
}

pub async fn status(json: bool) -> Result<()> {
    let (mut socket, model_id) = ipc::connect().await?;
    framing::write(
        &mut socket,
        &ReportRequest {
            protocol_version: PROTOCOL_VERSION,
            request_id: uuid::Uuid::new_v4().to_string(),
            model_id,
            operation: ReportOperation::Status,
        },
    )
    .await?;
    let snapshot: SolveSnapshot = framing::read(&mut socket)
        .await?
        .context("missing status response")?;
    if json {
        println!("{}", serde_json::to_string(&snapshot)?);
    } else {
        println!(
            "{:?} | primal {} | dual {} | {} s left",
            snapshot.phase,
            snapshot
                .effective
                .primal
                .map_or("—".into(), |p| p.bound.value.get().to_string()),
            snapshot
                .effective
                .dual
                .map_or("—".into(), |d| d.value.get().to_string()),
            snapshot.remaining_ms / 1000,
        );
    }
    Ok(())
}

async fn open(path: Option<&Path>) -> Result<Option<(File, u64)>> {
    let Some(path) = path else { return Ok(None) };
    let file = File::open(path)
        .await
        .with_context(|| format!("open {}", path.display()))?;
    let metadata = file.metadata().await?;
    ensure!(metadata.is_file(), "report artifact must be a regular file");
    Ok(Some((file, metadata.len())))
}

fn size(file: &Option<(File, u64)>) -> u64 {
    file.as_ref().map_or(0, |(_, bytes)| *bytes)
}
