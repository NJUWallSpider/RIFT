use super::{Environment, PROFILE, string};
use crate::{agent::codex::Client, session::SessionPaths};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

// Dependency order matters when building directly against an external Mathlib.
const MODULES: [(&str, &str); 2] = [
    (
        "Sparse",
        include_str!("../../../../../lean/RIFT/Sparse.lean"),
    ),
    ("Goals", include_str!("../../../../../lean/RIFT/Goals.lean")),
];

fn lean_installation() -> Result<(PathBuf, PathBuf, PathBuf)> {
    let prefix = env::var_os("RIFT_LEAN_PREFIX")
        .map(PathBuf::from)
        .or_else(|| {
            let home = env::var_os("ELAN_HOME")
                .map(PathBuf::from)
                .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".elan")))?;
            Some(home.join("toolchains/leanprover--lean4---v4.36.0"))
        })
        .context("set RIFT_LEAN_PREFIX to the Lean 4.36.0 installation")?;
    let project = crate::config::data_dir()?.join("lean/4.36.0");
    let packages = env::var_os("RIFT_MATHLIB_PACKAGES")
        .map(PathBuf::from)
        .unwrap_or_else(|| project.join(".lake/packages"));
    ensure!(
        prefix.join("bin/lean").is_file()
            && packages
                .join("mathlib/.lake/build/lib/lean/Mathlib.olean")
                .is_file(),
        "Lean 4.36.0 and Mathlib required. Run lean/setup.sh or set RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES"
    );
    let prefix = prefix.canonicalize()?;
    let packages = packages.canonicalize()?;
    Ok((prefix, project, packages))
}

fn stage_modules(prefix: &Path, project: &Path, packages: &Path, root: &Path) -> Result<String> {
    // The shared modules take precedence over workspace and peer modules.
    let mut imports = vec![root.to_owned(), PathBuf::from(".")];
    for entry in fs::read_dir(packages)? {
        let lib = entry?.path().join(".lake/build/lib/lean");
        if lib.is_dir() {
            imports.push(lib);
        }
    }
    imports[2..].sort();
    let imports = env::join_paths(imports)?
        .into_string()
        .ok()
        .context("non-UTF-8 Lean path")?;

    fs::create_dir_all(root.join("RIFT"))?;
    let built = project.join(".lake/build/lib/lean");
    let mut reuse = true;
    for (name, contents) in MODULES {
        let source = format!("RIFT/{name}.lean");
        let artifacts = ["olean", "olean.server", "olean.private", "ir", "ir.sig"]
            .map(|ext| format!("RIFT/{name}.{ext}"));
        fs::write(root.join(&source), contents)?;
        // A changed dependency invalidates all downstream compiled modules.
        reuse &= fs::read_to_string(project.join(&source)).is_ok_and(|s| s == contents)
            && artifacts.iter().all(|file| built.join(file).is_file());
        if reuse {
            for file in &artifacts {
                fs::copy(built.join(file), root.join(file))?;
            }
        } else {
            let output = Command::new(prefix.join("bin/lean"))
                .current_dir(root)
                .env("LEAN_PATH", &imports)
                .args(["-o", &artifacts[0], &source])
                .output()
                .with_context(|| format!("precompile RIFT.{name}"))?;
            ensure!(
                output.status.success(),
                "failed to precompile RIFT.{name}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        for file in std::iter::once(source).chain(artifacts) {
            fs::set_permissions(root.join(file), fs::Permissions::from_mode(0o444))?;
        }
    }
    Ok(imports)
}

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
        let (prefix, project, packages) = lean_installation()?;
        let imports = stage_modules(&prefix, &project, &packages, &self.tools_root.join("lean"))?;
        self.access.insert(string(&prefix)?, "read");
        self.access.insert(string(&packages)?, "read");
        let path = format!("{}/bin:{}", string(&prefix)?, self.environment["PATH"]);
        self.environment.extend([
            ("PATH".into(), path),
            ("LEAN_PATH".into(), imports),
            ("LEAN_NUM_THREADS".into(), threads.to_string()),
            ("MATHLIB_SRC".into(), string(&packages.join("mathlib"))?),
        ]);
        Ok(())
    }

    /// Agent 2 sees Agent 1's files through the peer mirror.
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

#[test]
#[ignore = "requires Lean 4.36.0 and cached Mathlib"]
fn verifier_checks_current_lean_goal() -> Result<()> {
    let (prefix, project, packages) = lean_installation()?;
    let work = tempfile::tempdir()?;
    let root = work.path().join("tools/lean");
    let imports = stage_modules(&prefix, &project, &packages, &root)?;
    for file in fs::read_dir(root.join("RIFT"))? {
        assert!(file?.metadata()?.permissions().readonly());
    }
    let compile = |file: &str| -> Result<()> {
        let output = Command::new(prefix.join("bin/lean"))
            .current_dir(work.path())
            .env("LEAN_PATH", &imports)
            .args(["-o", &format!("{file}.olean"), &format!("{file}.lean")])
            .output()?;
        ensure!(
            output.status.success(),
            "{file}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    };
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lean/tests");
    let check = |name: &str| {
        let file = format!("{name}.lean");
        fs::copy(tests.join(&file), work.path().join(file))?;
        compile(name)
    };
    for b in ["4", "9999 / 2500"] {
        fs::write(
            work.path().join("Result.lean"),
            format!("import Mathlib.Basic.Real.Basic\ndef b : ℚ := {b}\n"),
        )?;
        compile("Result")?;
        check("Bound")?;
    }
    check("Upper")?;
    check("Stale")?;
    check("Infeasible")?;
    check("Unbounded")
}
