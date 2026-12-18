use crate::{cli::Report, framing, ipc};
use anyhow::{Context, Result, ensure};
use rift_core::{
    protocol::{PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse},
    state::AdaptiveStatus,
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
            let (file, solution_bytes) = open(&path).await?;
            (
                ReportOperation::PrimalSolution { solution_bytes },
                Some((file, solution_bytes)),
            )
        }
        Report::Bound { value, evidence } => {
            let (file, evidence_bytes) = open(&evidence).await?;
            (
                ReportOperation::DualBound {
                    value: value.try_into()?,
                    evidence_bytes,
                },
                Some((file, evidence_bytes)),
            )
        }
        Report::Infeasible { evidence } => {
            let (file, evidence_bytes) = open(&evidence).await?;
            (
                ReportOperation::Infeasible { evidence_bytes },
                Some((file, evidence_bytes)),
            )
        }
        Report::Unbounded { evidence } => {
            let (file, evidence_bytes) = open(&evidence).await?;
            (
                ReportOperation::Unbounded { evidence_bytes },
                Some((file, evidence_bytes)),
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

pub async fn finish(agent: rift_core::event::FinishAgent) -> Result<u8> {
    let role = match agent {
        rift_core::event::FinishAgent::Solve => "solve",
        rift_core::event::FinishAgent::Proof => "proof",
    };
    let current = std::env::var("RIFT_AGENT").context("no active RIFT agent")?;
    ensure!(
        current == role,
        "rift {role} finish belongs to the other agent. This is the {current} workspace."
    );
    let request = request(ReportOperation::Finish { agent })?;
    let response: ReportResponse = exchange(&request, None).await?;
    ensure!(
        response.request_id == request.request_id,
        "finish response ID does not match"
    );
    println!("{}", serde_json::to_string(&response)?);
    Ok(if response.accepted { 0 } else { 1 })
}

pub async fn status(json: bool) -> Result<()> {
    let status: AdaptiveStatus = exchange(&request(ReportOperation::Status)?, None).await?;
    if json {
        println!("{}", serde_json::to_string(&status)?);
    } else {
        println!(
            "{:?} | primal {} | dual {}",
            status.phase,
            status
                .effective
                .primal
                .map_or("—".into(), |p| p.bound.value.get().to_string()),
            status
                .effective
                .dual
                .map_or("—".into(), |d| d.value.get().to_string()),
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

async fn open(path: &Path) -> Result<(File, u64)> {
    let file = File::open(path)
        .await
        .with_context(|| format!("open {}", path.display()))?;
    let metadata = file.metadata().await?;
    ensure!(metadata.is_file(), "report artifact must be a regular file");
    ensure!(metadata.len() > 0, "report artifact file is empty");
    Ok((file, metadata.len()))
}
