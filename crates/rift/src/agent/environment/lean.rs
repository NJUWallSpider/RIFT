use super::{Environment, PROFILE, string};
use crate::{agent::codex::Client, session::SessionPaths};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{env, fs, path::PathBuf, time::Duration};

impl Environment {
    pub(crate) fn prepare_lean(&mut self, paths: &SessionPaths, threads: u32) -> Result<()> {
        self.environment
            .insert("RIFT_SOURCE".into(), string(&paths.model())?);
        fs::write(
            self.tools_root.join("Dump.lean"),
            include_str!("../../../../../lean/Dump.lean"),
        )?;
        fs::write(
            self.tools_root.join("check_expand.py"),
            include_str!("../../../../../lean/check_expand.py"),
        )?;
        if crate::bootstrap::using_fixtures() && env::var_os("RIFT_LEAN_PREFIX").is_none() {
            return Ok(());
        }
        let prefix = env::var_os("RIFT_LEAN_PREFIX")
            .map(PathBuf::from)
            .or_else(|| {
                let home = env::var_os("ELAN_HOME")
                    .map(PathBuf::from)
                    .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".elan")))?;
                Some(home.join("toolchains/leanprover--lean4---v4.36.0"))
            })
            .context("set RIFT_LEAN_PREFIX to the Lean 4.36.0 installation")?;
        let packages = env::var_os("RIFT_MATHLIB_PACKAGES")
            .map(PathBuf::from)
            .unwrap_or(crate::config::data_dir()?.join("lean/4.36.0/.lake/packages"));
        ensure!(
            prefix.join("bin/lean").is_file()
                && packages
                    .join("mathlib/.lake/build/lib/lean/Mathlib.olean")
                    .is_file(),
            "Lean 4.36.0 and Mathlib required. Run lean/setup.sh or set RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES"
        );
        let prefix = prefix.canonicalize()?;
        let packages = packages.canonicalize()?;
        let mut imports = vec![PathBuf::from(".")];
        for entry in fs::read_dir(&packages)? {
            let lib = entry?.path().join(".lake/build/lib/lean");
            if lib.is_dir() {
                imports.push(lib);
            }
        }
        imports[1..].sort();
        self.access.insert(string(&prefix)?, "read");
        self.access.insert(string(&packages)?, "read");
        let path = format!("{}/bin:{}", string(&prefix)?, self.environment["PATH"]);
        self.environment.extend([
            ("PATH".into(), path),
            (
                "LEAN_PATH".into(),
                env::join_paths(imports)?
                    .into_string()
                    .ok()
                    .context("non-UTF-8 Lean path")?,
            ),
            ("LEAN_NUM_THREADS".into(), threads.to_string()),
            ("MATHLIB_SRC".into(), string(&packages.join("mathlib"))?),
        ]);
        Ok(())
    }

    /// Share one prepared, read-only toolchain. Only the workspace and scratch
    /// directory change. Agent 2 sees Agent 1's files through the peer mirror.
    pub(crate) fn for_proof(&self, paths: &SessionPaths) -> Result<Self> {
        let mut proof = self.clone();
        proof.access.remove(&string(&self.cwd)?);
        proof.cwd = paths.proof.join("workspace");
        let scratch = proof.cwd.join("tmp");
        fs::create_dir_all(&scratch)?;
        proof.access.insert(string(&proof.cwd)?, "write");
        proof
            .access
            .insert(string(&proof.cwd.join("peer"))?, "read");
        proof.environment.insert("TMPDIR".into(), string(&scratch)?);
        proof
            .environment
            .insert("UV_CACHE_DIR".into(), string(&scratch.join("uv-cache"))?);
        proof
            .environment
            .insert("TMPPREFIX".into(), string(&scratch.join("zsh"))?);
        proof
            .environment
            .insert("RIFT_AGENT".into(), "proof".into());
        proof.highs_source = None;
        Ok(proof)
    }

    /// Execute submitted Lean code inside the proof session's permissions.
    pub(crate) async fn check_expand(&self, client: &Client, n: u64) -> Result<String> {
        let result = client.request_with_timeout(
            "command/exec",
            json!({
                "command": [self.base_python, "-I", self.tools_root.join("check_expand.py"), n.to_string()],
                "cwd": self.cwd, "permissionProfile": PROFILE, "env": self.environment,
                "timeoutMs": 420000, "outputBytesCap": 8192,
            }),
            Duration::from_secs(425),
        ).await?;
        let output = result["stdout"].as_str().unwrap_or("").trim();
        if result["exitCode"] == 0 && output.starts_with("PASS.") {
            Ok(format!(
                "{output}\n本版本展开与原始 MPS 完全对应。继续完成等价证明和定理组合。"
            ))
        } else {
            let stderr = result["stderr"].as_str().unwrap_or("");
            anyhow::bail!("{output} {stderr}")
        }
    }
}
