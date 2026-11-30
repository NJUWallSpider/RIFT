use crate::{cli::Report, framing, ipc};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ClaimId,
    protocol::{PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse},
    state::SolveSnapshot,
};
use serde::de::DeserializeOwned;
use std::path::Path;
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWrite, AsyncWriteExt},
};

pub async fn submit(command: Report) -> Result<bool> {
    let (operation, artifact) = match command {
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
    let request = request(operation)?;
    let response: ReportResponse = exchange(&request, artifact).await?;
    ensure!(
        response.request_id == request.request_id,
        "report response ID does not match"
    );
    println!("{}", serde_json::to_string(&response)?);
    Ok(response.accepted)
}

pub async fn status(json: bool) -> Result<()> {
    let snapshot: SolveSnapshot = exchange(&request(ReportOperation::Status)?, None).await?;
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

fn request(operation: ReportOperation) -> Result<ReportRequest> {
    Ok(ReportRequest {
        protocol_version: PROTOCOL_VERSION,
        request_id: uuid::Uuid::new_v4().to_string(),
        model_id: std::env::var("RIFT_MODEL_ID")
            .context("no active RIFT model")?
            .parse()?,
        operation,
    })
}

async fn exchange<T: DeserializeOwned>(
    request: &ReportRequest,
    artifact: Option<(File, u64)>,
) -> Result<T> {
    #[cfg(target_os = "linux")]
    if let Some(directory) = std::env::var_os("RIFT_REPORT_MAILBOX") {
        return crate::ipc_relay::exchange(Path::new(&directory), request, artifact).await;
    }
    let mut socket = ipc::connect().await?;
    write_request(&mut socket, request, artifact).await?;
    socket.shutdown().await?;
    framing::read(&mut socket)
        .await?
        .context("missing report response")
}

pub(crate) async fn write_request(
    writer: &mut (impl AsyncWrite + Unpin),
    request: &ReportRequest,
    artifact: Option<(File, u64)>,
) -> Result<()> {
    framing::write(writer, request).await?;
    if let Some((file, length)) = artifact {
        let sent = tokio::io::copy(&mut file.take(length), writer).await?;
        ensure!(sent == length, "report file changed size during transfer");
    }
    writer.flush().await?;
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
