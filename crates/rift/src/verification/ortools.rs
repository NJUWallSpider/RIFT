//! The session venv links only these wheel roots. The rest of the host
//! interpreter, including the private worker state, stays outside the sandbox.
use super::{Engine, Role, digest};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

pub(super) fn checked_packages(
    home: &Path,
    version: &str,
    manifest: &Value,
) -> Result<Vec<PathBuf>> {
    let site = home.join("site").canonicalize()?;
    let expected = manifest.as_object().context("missing OR-Tools manifest")?;
    let dist = format!("ortools-{version}.dist-info");
    let mut roots = Vec::new();
    for name in ["ortools", "pybind11_abseil", &dist, "ortools.libs"] {
        let path = site.join(name);
        if name == "ortools.libs" && !path.try_exists()? {
            continue;
        }
        ensure!(
            path.symlink_metadata()?.is_dir(),
            "invalid OR-Tools package {name}"
        );
        roots.push(path);
    }
    let mut pending = roots.clone();
    let mut seen = 0;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if entry.file_name() != "__pycache__" {
                    pending.push(path);
                }
                continue;
            }
            let key = path
                .strip_prefix(&site)?
                .to_str()
                .context("invalid OR-Tools path")?;
            ensure!(
                kind.is_file()
                    && entry.metadata()?.permissions().mode() & 0o222 == 0
                    && expected.get(key).is_some_and(Value::is_string)
                    && expected[key] == digest(&fs::read(&path)?),
                "unexpected or modified OR-Tools file {key}"
            );
            seen += 1;
        }
    }
    ensure!(
        seen == expected.len()
            && expected
                .keys()
                .any(|k| k.starts_with("ortools/sat/python/cp_model_helper.") && k.ends_with(".so"))
            && expected.keys().any(|k| k.starts_with("ortools/.libs/")),
        "incomplete OR-Tools deployment"
    );
    Ok(roots)
}

impl Engine {
    /// One import overlaps model preparation, Lean preload and both agents.
    /// Never run a session .pth, broker hook or workspace module on the host.
    pub(crate) async fn warm_ortools(self, log: PathBuf, stop: CancellationToken) {
        let start = Instant::now();
        let mut cmd = Command::new(&self.python);
        cmd.env_clear()
            .current_dir(&self.home)
            .env("PATH", "/usr/bin:/bin")
            .env("OMP_NUM_THREADS", "1")
            .env("OPENBLAS_NUM_THREADS", "1")
            .env("VECLIB_MAXIMUM_THREADS", "1")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .args(["-I", "-B", "-S", "-c",
                "import sys; sys.path.insert(0, sys.argv[1]); from ortools.sat.python import cp_model; cp_model.CpModel()"])
            .arg(self.home.join("site"));
        let warm = async {
            let mut process = self.resources.spawn(cmd, Role::Proof)?;
            let status = process.wait().await?;
            ensure!(status.success(), "CP-SAT import exited with {status}");
            Ok::<_, anyhow::Error>(())
        };
        let result = tokio::select! {
            biased;
            _ = stop.cancelled() => return,
            r = tokio::time::timeout(Duration::from_secs(90), warm) => r.context("CP-SAT import timed out").and_then(|x| x),
        };
        let mut report = match result {
            Ok(()) => json!({"status":"ready"}),
            Err(e) => json!({"status":"skipped", "reason":e.to_string()}),
        };
        report["elapsed_ms"] = json!(start.elapsed().as_millis());
        let _ = crate::session::write_json(&log, &report);
    }
}
