use crate::{cli::Report, framing, ipc};
use anyhow::{Context, Result, ensure};
use rift_core::{
    event::ModelBinding,
    protocol::{
        MAX_MODEL_SOURCE, PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse,
    },
    state::AdaptiveStatus,
};
use serde::de::DeserializeOwned;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};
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
        Report::Bound { value } => (
            ReportOperation::DualBound {
                value: value.try_into()?,
            },
            None,
        ),
        Report::Infeasible => (ReportOperation::Infeasible, None),
        Report::Unbounded => (ReportOperation::Unbounded, None),
        Report::Retract { claim_id } => (ReportOperation::Retract { claim_id }, None),
    };
    send(operation, artifact).await
}

async fn send(operation: ReportOperation, artifact: Option<(File, u64)>) -> Result<bool> {
    let request = request(operation)?;
    let response: ReportResponse = exchange(&request, artifact).await?;
    ensure!(
        response.request_id == request.request_id,
        "report response ID does not match"
    );
    println!("{}", serde_json::to_string(&response)?);
    Ok(response.accepted)
}

fn require_adaptive() -> Result<()> {
    ensure!(
        std::env::var("RIFT_AGENT").as_deref() == Ok("adaptive"),
        "this command is only available in the Adaptive workspace"
    );
    Ok(())
}

pub async fn finish(olean: PathBuf) -> Result<u8> {
    require_adaptive()?;
    let status: AdaptiveStatus = exchange(&request(ReportOperation::Status)?, None).await?;
    ensure!(
        !status.no_verify,
        "proof submission disabled in --no-verify mode"
    );
    let goal_id = status
        .proof
        .id()
        .context("no_active_goal: check rift status --json")?;
    ensure!(
        status.proof.accepts(),
        "proof not ready: {:?} {}",
        status.proof.status,
        status.proof.last_error.as_deref().unwrap_or("")
    );
    let binding_revision = ModelBinding::for_proof(status.binding.as_ref())
        .map_err(anyhow::Error::msg)?
        .revision;
    let (file, archive_bytes) = crate::proof::archive::snapshot(&olean)?;
    let op = ReportOperation::ProofFinish {
        goal_id,
        binding_revision,
        archive_bytes,
    };
    Ok(u8::from(
        !send(op, Some((File::from_std(file), archive_bytes))).await?,
    ))
}

pub async fn bind(module: String, declaration: String) -> Result<u8> {
    require_adaptive()?;
    ensure!(
        std::env::var_os("RIFT_NO_VERIFY").is_none(),
        "model binding disabled in --no-verify mode"
    );
    ensure!(
        valid_name(&module) && valid_name(&declaration),
        "expected dotted Lean identifiers"
    );
    let workspace =
        PathBuf::from(std::env::var_os("RIFT_WORKSPACE").context("no active workspace")?);
    let (file, source_bytes) = snapshot(&workspace, &module)?;
    let op = ReportOperation::ModelBind {
        module,
        declaration,
        source_bytes,
    };
    Ok(u8::from(
        !send(op, Some((File::from_std(file), source_bytes))).await?,
    ))
}

pub(crate) fn valid_name(name: &str) -> bool {
    name.len() <= 512
        && name.split('.').all(|part| {
            let mut chars = part.chars();
            chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
                && chars.all(|c| c == '_' || c == '\'' || c.is_alphanumeric())
        })
}

// Freeze plain .lean sources only. The host rebuilds dependencies from this stream,
// never resolving a path in a running agent's workspace or loading its object files.
fn snapshot(workspace: &Path, module: &str) -> Result<(fs::File, u64)> {
    fn collect(dir: &Path, prefix: &str, files: &mut BTreeMap<String, PathBuf>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let ty = entry.file_type()?;
            if ty.is_dir() && !name.contains('.') && valid_name(&name) && name != "tmp" {
                let next = format!("{prefix}{name}.");
                ensure!(next.len() < 512, "Lean module path is too long");
                collect(&entry.path(), &next, files)?;
            } else if ty.is_file()
                && let Some(stem) = name.strip_suffix(".lean")
                && !stem.contains('.')
                && valid_name(stem)
            {
                ensure!(files.len() < 1024, "more than 1024 Lean sources");
                files.insert(format!("{prefix}{stem}"), entry.path());
            }
        }
        Ok(())
    }
    let mut files = BTreeMap::new();
    collect(workspace, "", &mut files)?;
    ensure!(
        files.contains_key(module),
        "no Lean source for {module} under {}",
        workspace.display()
    );
    let mut archive = tempfile::tempfile_in(workspace)?;
    let mut bytes = 0;
    for (name, path) in files {
        let mut source = String::new();
        fs::File::open(&path)?
            .take(MAX_MODEL_SOURCE - bytes + 1)
            .read_to_string(&mut source)
            .with_context(|| format!("read {}", path.display()))?;
        ensure!(
            source.len() as u64 <= MAX_MODEL_SOURCE - bytes,
            "model snapshot exceeds 256 MiB"
        );
        serde_json::to_writer(&mut archive, &(name, source))?;
        archive.write_all(b"\n")?;
        bytes = archive.stream_position()?;
        ensure!(bytes <= MAX_MODEL_SOURCE, "model snapshot exceeds 256 MiB");
    }
    archive.rewind()?;
    Ok((archive, bytes))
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
        if let Some(goal) = &status.adaptive.goal {
            println!("adaptive goal {}", serde_json::to_string(goal)?);
        }
        if status.no_verify {
            println!("--no-verify · Adaptive conclusions are agent-reported");
        } else {
            println!("proof {}", serde_json::to_string(&status.proof)?);
        }
        if let Some(binding) = status.binding {
            println!(
                "{} #{} {:?} | {} | {} | {}",
                if binding.status == rift_core::event::BindingStatus::Translated {
                    "input"
                } else {
                    "binding"
                },
                binding.revision,
                binding.status,
                binding.module,
                binding.declaration,
                binding.detail
            );
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_snapshot_is_deterministic_and_does_not_follow_links() -> Result<()> {
        let root = tempfile::tempdir()?;
        let p = root.path();
        fs::create_dir(p.join("Data"))?;
        fs::write(p.join("Data/Inputs.lean"), "def n := 5\n")?;
        fs::write(p.join("Base.lean"), "import Data.Inputs")?;
        fs::write(p.join("Base.olean"), b"ignore")?;
        std::os::unix::fs::symlink(p.join("Data"), p.join("Link"))?;
        std::os::unix::fs::symlink(p.join("Base.lean"), p.join("Alias.lean"))?;
        let (mut file, n) = snapshot(p, "Base")?;
        fs::write(p.join("Base.lean"), "def altered := true")?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        assert_eq!(text.len() as u64, n);
        assert_eq!(
            text,
            "[\"Base\",\"import Data.Inputs\"]\n[\"Data.Inputs\",\"def n := 5\\n\"]\n"
        );
        assert!(snapshot(p, "Alias").is_err());
        for bad in [
            "",
            ".",
            "../Base",
            "Base..Input",
            "1base",
            "/tmp/foo",
            "a:b",
        ] {
            assert!(!valid_name(bad));
        }
        assert!(valid_name("Model.配置'"));
        Ok(())
    }
}
