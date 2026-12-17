//! The controller and the standalone replay command share this embedded verifier.
pub mod profile;
pub mod session;
use crate::{runtime::process::capture, session::PreparedModel};
use anyhow::{Context, Result, ensure};
use rift_core::{
    bounds::ObjectiveSense,
    controller::{ProofGoal, ProofKind, ProofPath, ProofReceipt},
};
use std::{ffi::OsString, fs, path::Path, time::Duration};
use tokio::process::Command;

fn install(dir: &Path) -> Result<()> {
    macro_rules! embed {
        ($($name:literal),+) => {
            $(fs::write(dir.join($name), include_bytes!(concat!("../../../proof/", $name)))?;)+
        }
    }
    embed!(
        "verify.py",
        "setup.py",
        "lean-toolchain",
        "lakefile.toml",
        "lake-manifest.json",
        "InspectMPS.lean",
        "RiftPrelude.lean",
        "broker.py",
        "facts.py",
        "RiftCP.lean",
        "comparator.json",
        "NativeGate.lean",
        "RiftModel.lean",
        "RiftMPS.lean",
        "Export.lean"
    );
    Ok(())
}

fn command(dir: &Path) -> Result<Command> {
    install(dir)?;
    let mut cmd = Command::new("python3");
    cmd.args(["-I", "-S"]).arg(dir.join("verify.py"));
    if let Some(s) = profile::load() {
        cmd.env("RIFT_LEAN_PREFIX", s.prefix)
            .env("RIFT_MATHLIB", s.mathlib);
        if let Some(lib) = s.lib {
            cmd.env("RIFT_LEAN_LIB", lib);
        }
    }
    cmd.env_remove("RIFT_HOST_STAGE")
        .env_remove("RIFT_PROOF_CACHE")
        .env_remove("RIFT_FACT_CACHE")
        .env_remove("RIFT_SOLVER_SITE")
        .env_remove("RIFT_BROKER_ALLOWED");
    Ok(cmd)
}

pub async fn standalone(args: Vec<OsString>) -> Result<u8> {
    let dir = tempfile::tempdir()?;
    let status = command(dir.path())?.args(args).status().await?;
    Ok(if status.success() { 0 } else { 1 })
}

pub async fn verify(
    goal: &ProofGoal,
    model: &PreparedModel,
    proof: &Path,
    remaining: Duration,
    broker: Option<&crate::broker::Broker>,
    session: Option<&session::Session>,
) -> Result<ProofReceipt> {
    ensure!(
        model.id == goal.model && model.sense == goal.sense,
        "wrong proof model"
    );
    let dir = tempfile::tempdir()?;
    let mut cmd = command(dir.path())?;
    let (kind, value) = match &goal.kind {
        ProofKind::Bound(b) => (
            if b.optimal { "optimal" } else { "bound" },
            Some(b.decimal.clone()),
        ),
        ProofKind::Infeasible => ("infeasible", None),
        ProofKind::Unbounded => ("unbounded", None),
    };
    let sense = match goal.sense {
        ObjectiveSense::Minimize => "min",
        ObjectiveSense::Maximize => "max",
    };
    let mode = crate::broker::mode();
    let _permit = if let Some(session) = session {
        session.configure(&mut cmd);
        session.formal_permit().await?
    } else {
        None
    };
    if let Some(broker) = broker {
        broker.configure_replay(&mut cmd);
    }
    cmd.arg("verify")
        .arg("--offline")
        .arg(proof)
        .arg("--model")
        .arg(model.checker.model_path())
        .args(["--kind", kind, "--sense", sense, "--mode", &mode]);
    if let Some(v) = &value {
        cmd.arg(format!("--value={v}"));
    }
    let (status, output, error) = capture(cmd, remaining).await?;
    ensure!(status.success(), "{}", error.trim());
    #[derive(serde::Deserialize)]
    struct Receipt {
        path: ProofPath,
        kind: String,
        value: Option<String>,
        sense: String,
    }
    let receipt: Receipt = serde_json::from_str(&output).context("invalid proof receipt")?;
    ensure!(
        receipt.sense == sense && receipt.kind == kind && receipt.value == value,
        "verifier returned a different statement"
    );
    Ok(ProofReceipt {
        path: receipt.path,
        detail: output.trim().to_owned(),
    })
}
