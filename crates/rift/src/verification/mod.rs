//! Host-only VERIFT boundary. Author paths and executables never enter commands.
mod audit;
pub use audit::{export, replay};
mod install;
mod managed;
pub use install::{copy_skill, doctor, setup};
mod receipt;
pub mod snapshot;
use crate::{
    config::{VerificationSettings, data_dir},
    runtime::resources::{Resources, Role},
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{
    ModelId,
    bounds::ObjectiveSense,
    miplib::SolutionChecker,
    proof::{Attempt, Receipt},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};
use tokio::process::Command;

pub(crate) fn private_temp() -> std::io::Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
}

pub fn home() -> Result<PathBuf> {
    Ok(std::env::var_os("RIFT_VERIFT_HOME")
        .map(PathBuf::from)
        .unwrap_or(data_dir()?.join(format!(
            "verift-0.3.0-{}-{}",
            &digest(SOURCES)[..12],
            &digest(LOCK)[..12]
        ))))
}

pub fn read(path: &Path) -> Result<Value> {
    ensure!(
        path.symlink_metadata()?.is_file() && path.metadata()?.len() <= 64 << 20,
        "invalid JSON document"
    );
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

#[derive(Clone)]
pub struct Engine {
    pub home: PathBuf,
    pub python: PathBuf,
    binary: PathBuf,
    pub doctor: Value,
    pub settings: VerificationSettings,
    pub resources: Arc<Resources>,
    pub state: PathBuf,
}

const LOCK: &[u8] = include_bytes!("../../../../dependencies.json");
const SOURCES: &[u8] = include_bytes!("../../../../scripts/verift-source.sha256");
pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn highs() -> Result<PathBuf> {
    Ok(rift_core::dependencies::library("highs")
        .context("missing RIFT HiGHS")?
        .canonicalize()?)
}
impl Engine {
    pub fn load(
        settings: &VerificationSettings,
        resources: Arc<Resources>,
        state: PathBuf,
    ) -> Result<Self> {
        let home = home()?
            .canonicalize()
            .context("VERIFT 0.3.0 not installed")?;
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            home.metadata()?.permissions().mode() & 0o077 == 0,
            "insecure VERIFT installation"
        );
        for required in ["lean/bin/lean", "packages/mathlib", "site/ortools/.libs"] {
            ensure!(
                home.join(required).exists(),
                "missing VERIFT component {required}"
            );
        }
        #[cfg(target_os = "linux")]
        ensure!(home.join("bwrap").is_file(), "missing sandbox launcher");
        let binary = home.join("site/verift/_bin/verift").canonicalize()?;
        let doctor = read(&home.join("doctor.json"))?;
        ensure!(
            fs::read(home.join("dependencies.json"))? == LOCK,
            "changed RIFT solver lock"
        );
        let installed = &doctor["rift"];
        ensure!(
            installed["lock"] == digest(LOCK) && installed["sources"] == digest(SOURCES),
            "stale RIFT solver deployment"
        );
        for (name, path) in [
            ("binary", binary.clone()),
            ("native", home.join("site/verift/_native.abi3.so")),
            ("highs", highs()?),
        ] {
            ensure!(
                installed[name] == digest(&fs::read(&path)?),
                "changed {name} build"
            );
        }
        ensure!(
            home.join("highs-library").canonicalize()? == highs()?,
            "wrong HiGHS path"
        );
        let libraries = installed["ortools"]
            .as_object()
            .context("missing OR-Tools files")?;
        let mut seen = 0;
        for name in ["ortools/.libs", "ortools.libs"] {
            let dir = home.join("site").join(name);
            if !dir.exists() {
                continue;
            }
            for file in fs::read_dir(dir)? {
                let file = file?;
                let key = format!("{name}/{}", file.file_name().to_string_lossy());
                ensure!(
                    file.file_type()?.is_file()
                        && libraries.get(&key).is_some_and(|x| x.is_string()),
                    "unexpected OR-Tools library {key}"
                );
                ensure!(
                    libraries[&key] == digest(&fs::read(file.path())?),
                    "changed OR-Tools library {key}"
                );
                seen += 1;
            }
        }
        ensure!(
            seen > 0 && seen == libraries.len(),
            "incomplete OR-Tools deployment"
        );
        let ortools = crate::package::locked_wheels(true)?
            .find(|(k, _)| *k == "ortools")
            .context("missing OR-Tools pin")?
            .1;
        let ortools = crate::package::wheel_filename(ortools)
            .split('-')
            .nth(1)
            .unwrap();
        ensure!(
            doctor["solvers"]["highs"]["version"] == rift_core::dependencies::version("highs"),
            "HiGHS version mismatch"
        );
        ensure!(
            doctor["kernel"]["status"] == "ready"
                && doctor["kernel"]["toolchain_id"]
                    .as_str()
                    .is_some_and(|s| s.len() == 64),
            "VERIFT kernel unavailable"
        );
        let mut settings = settings.clone();
        settings.native &= doctor["native"]["status"] == "ready";
        settings.cp_sat &= doctor["solvers"]["cp-sat"]["status"] == "ready"
            && doctor["solvers"]["cp-sat"]["version"] == ortools;
        settings.highs_numeric &= doctor["solvers"]["highs"]["status"] == "ready";
        let python = home.join(".venv/bin/python");
        ensure!(python.is_file(), "missing isolated Python");
        Ok(Self {
            home,
            python,
            binary,
            doctor,
            settings,
            resources,
            state,
        })
    }

    pub fn require_library(&self, worker: &crate::session::BaselineManifest) -> Result<()> {
        if worker.name == "highs"
            && let Some(hash) = &worker.library_hash
        {
            ensure!(
                file_id(&highs()?)?.to_string() == *hash,
                "Baseline uses a different HiGHS build from RIFT's approved solver set"
            );
        }
        Ok(())
    }
    pub fn policy_manifest(&self) -> Value {
        serde_json::json!({
            "settings":self.settings,
            "kernel":self.doctor["kernel"],
            "solvers":self.doctor["solvers"],
            "native":self.doctor["native"],
            "source_sha256":digest(SOURCES),
            "lock_sha256":digest(LOCK)
        })
    }
    fn solver_paths(&self) -> Result<std::collections::BTreeMap<&'static str, PathBuf>> {
        let mut env = std::collections::BTreeMap::from([
            ("RIFT_VERIFT_HOME", self.home.clone()),
            ("VERIFT_RIFT_LOCK", self.home.join("dependencies.json")),
            ("VERIFT_HIGHS_LIBRARY", highs()?),
            (
                "VERIFT_PACKAGES",
                self.home.join("packages").canonicalize()?,
            ),
            ("VERIFT_LEAN_PREFIX", self.home.join("lean").canonicalize()?),
            (
                "VERIFT_SOLVER_LIBS",
                self.home.join("site/ortools/.libs").canonicalize()?,
            ),
        ]);
        if cfg!(target_os = "linux") {
            env.insert("COMPARATOR_BWRAP", self.home.join("bwrap").canonicalize()?);
        }
        Ok(env)
    }

    pub fn command(&self, exe: &Path, cwd: &Path) -> Result<Command> {
        let mut cmd = Command::new(exe);
        cmd.env_clear()
            .current_dir(cwd)
            .stdin(Stdio::null())
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", cwd)
            .env("VERIFT_STATE_DIR", &self.state)
            .envs(self.solver_paths()?);
        Ok(cmd)
    }
    pub async fn execute(&self, mut cmd: Command, cwd: &Path, label: &str) -> Result<()> {
        let out = cwd.join(format!("{label}.log"));
        let err = cwd.join(format!("{label}.err"));
        cmd.stdout(File::create_new(&out)?)
            .stderr(File::create_new(&err)?);
        let status = self.resources.spawn(cmd, Role::Proof)?.wait().await?;
        if !status.success() {
            let mut log = String::new();
            for path in [&out, &err] {
                use std::io::{Read, Seek, SeekFrom};
                let mut file = File::open(path)?;
                let len = file.metadata()?.len();
                file.seek(SeekFrom::Start(len.saturating_sub(4096)))?;
                let mut bytes = Vec::new();
                file.take(4096).read_to_end(&mut bytes)?;
                log.push_str(&String::from_utf8_lossy(&bytes));
            }
            let reason = match status.code() {
                Some(1) => "rejected",
                Some(2) => "unverified",
                Some(3) => "invocation error",
                _ => "worker failed",
            };
            bail!("{label} {reason} ({status}): {log}")
        }
        Ok(())
    }
    async fn pins(&self, job: &Job, dir: &Path, case: Option<&Path>) -> Result<()> {
        let mut cmd = self.command(&self.python, dir)?;
        cmd.args(["-I", "-B", "-c", include_str!("pins.py")])
            .arg(&job.model)
            .arg(job.requested.as_deref().unwrap_or("INFEASIBLE"))
            .arg(serde_json::to_string(&self.settings)?)
            .arg(serde_json::to_string(&self.doctor["solvers"])?)
            .arg(case.unwrap_or(Path::new("")));
        let model = job.model.clone();
        let id = job.id;
        let input = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut hash = blake3::Hasher::new();
            hash.update_reader(File::open(&model)?)?;
            ensure!(ModelId(hash.finalize()) == id, "frozen model changed");
            if model.extension().is_some_and(|e| e == "json") {
                return Ok(None);
            }
            Ok(Some(SolutionChecker::new(&model)?.exact_model(|| false)?))
        })
        .await??;
        if let Some(file) = input {
            cmd.stdin(file);
        }
        self.execute(cmd, dir, "pins").await
    }
    fn verift(&self, dir: &Path) -> Result<Command> {
        let mut cmd = self.command(&self.binary, dir)?;
        cmd.args([
            "--json",
            "--policy",
            "policy.json",
            "--expected-inputs",
            "inputs.json",
            "--expected-claim",
            "claim.json",
        ]);
        Ok(cmd)
    }

    /// A draft has its own pins and can resolve authorized facts or compile
    /// Lean. It never enters the controller's proof attempts or success gate.
    pub async fn draft(
        &self,
        mut job: Job,
        path: &Path,
        solve: bool,
        check: bool,
    ) -> Result<Value> {
        let case = path.join("case/case.json");
        let spec = read(&case)?;
        job.requested = match spec["claim"]["kind"].as_str() {
            Some("DUAL_BOUND") => Some(
                rift_core::exact::rational(
                    spec["claim"]["bound"].as_str().context("missing bound")?,
                )
                .context("bad bound")?
                .to_string(),
            ),
            Some("INFEASIBLE") => None,
            _ => bail!("unsupported draft claim"),
        };
        let dir = path.join("draft");
        fs::create_dir(&dir)?;
        self.pins(&job, &dir, Some(path)).await?;
        let job_dir = dir.join("job");
        let mut prepare = self.verift(&dir)?;
        prepare
            .args(["prepare", "--case"])
            .arg(&case)
            .arg("--out")
            .arg(&job_dir);
        self.execute(prepare, &dir, "prepare").await?;
        let mut result = serde_json::json!({"status":"prepared","draft":true});
        if solve {
            let mut cmd = self.verift(&dir)?;
            cmd.args(["--reuse", &self.settings.reuse, "solve", "--job"])
                .arg(&job_dir)
                .args(["--workers", "1"]);
            self.execute(cmd, &dir, "solve").await?;
            let facts = read(&dir.join("solve.log"))?;
            ensure!(facts["status"] == "resolved", "draft facts unresolved");
            result["status"] = serde_json::json!("resolved");
            for field in ["fact_hits", "fact_refs", "uses"] {
                result[field] = facts[field].clone();
            }
            result["solver_run_us"] = facts["metrics"]["solver_run_us"].clone();
        }
        if check {
            let mut cmd = self.verift(&dir)?;
            let editor = dir.join("editor");
            fs::create_dir(&editor)?;
            cmd.args(["check-lean", "--job"])
                .arg(&job_dir)
                .arg("--proof-dir")
                .arg(path.join("proof"))
                .arg("--editor")
                .arg(editor);
            self.execute(cmd, &dir, "check-lean").await?;
            let report = read(&dir.join("check-lean.log"))?;
            ensure!(report["status"] == "checked", "Lean draft incomplete");
            result["status"] = serde_json::json!("checked");
        }
        Ok(result)
    }

    pub async fn verify(&self, job: &Job, root: &Path, mode: Mode<'_>) -> Result<Receipt> {
        let dir = root.join("proof").join(&job.attempt.id);
        fs::create_dir_all(dir.parent().unwrap())?;
        fs::create_dir(&dir)?;
        let case = match mode {
            Mode::Verify(path) => Some(path),
            Mode::Replay(_) => None,
        };
        self.pins(job, &dir, case).await?;
        let mut cmd = self.verift(&dir)?;
        match mode {
            Mode::Verify(path) => {
                cmd.args(["--reuse", &self.settings.reuse, "verify", "--case"])
                    .arg(path.join("case/case.json"))
                    .arg("--proof-dir")
                    .arg(path.join("proof"));
            }
            Mode::Replay(bundle) => {
                cmd.args(["--reuse", "off", "replay", "--bundle"])
                    .arg(bundle);
            }
        }
        cmd.arg("--out").arg(dir.join("receipt.json"));
        self.execute(cmd, &dir, "verift").await?;
        let toolchain = &self.doctor["kernel"]["toolchain_id"];
        receipt::validate(&dir, job, toolchain, case.is_none())
    }
}

pub struct Job {
    pub model: PathBuf,
    pub id: ModelId,
    pub sense: ObjectiveSense,
    pub requested: Option<String>,
    pub attempt: Attempt,
}
pub enum Mode<'a> {
    Verify(&'a Path),
    Replay(&'a Path),
}

pub fn file_id(path: &Path) -> Result<ModelId> {
    Ok(ModelId(
        blake3::Hasher::new()
            .update_reader(File::open(path)?)?
            .finalize(),
    ))
}
fn offline(state: &Path) -> Result<Engine> {
    Engine::load(
        &crate::config::Settings::load()?.verification,
        Resources::prepare(rift_core::SessionId(uuid::Uuid::new_v4()), 4),
        state.to_owned(),
    )
}
pub fn solver_env(only_home: bool) -> Result<()> {
    let temp = private_temp()?;
    let e = offline(&temp.path().join("private"))?;
    if only_home {
        println!("{}", e.home.display())
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "environment":e.solver_paths()?, "verift":e.binary, "python":e.python,
                "solvers":e.doctor["solvers"]
            }))?
        );
    }
    Ok(())
}

pub async fn standalone(
    model: &Path,
    case: &Path,
    proof: &Path,
    requested: Option<String>,
    output: &Path,
) -> Result<()> {
    let model = model.canonicalize()?;
    let sense = if model.extension().is_some_and(|e| e == "json") {
        ObjectiveSense::Minimize
    } else {
        SolutionChecker::new(&model)?
            .inspect(|| false)?
            .objective_sense
    };
    let requested = requested
        .map(|s| {
            rift_core::exact::rational(&s)
                .map(|q| q.to_string())
                .context("invalid threshold")
        })
        .transpose()?;
    let (file, _, snapshot) = snapshot::pack(case, proof)?;
    fs::create_dir(output)?;
    let root = output.canonicalize()?;
    let path = root.join("submission");
    snapshot::unpack(file, &path, snapshot)?;
    let job = Job {
        id: file_id(&model)?,
        model,
        sense,
        requested,
        attempt: Attempt {
            goal: 1,
            id: "A1".into(),
            snapshot,
        },
    };
    let state = private_temp()?;
    let engine = offline(&state.path().join("private"))?;
    let receipt = engine.verify(&job, &root, Mode::Verify(&path)).await?;
    crate::session::write_json(&root.join("evidence.json"), &receipt)?;
    let fresh = private_temp()?;
    let second = offline(&fresh.path().join("private"))?
        .verify(
            &job,
            &root.join("replay"),
            Mode::Replay(&root.join(&receipt.bundle)),
        )
        .await?;
    compare(&receipt, &second)?;
    println!("{}", serde_json::to_string(&receipt)?);
    Ok(())
}
fn compare(first: &Receipt, second: &Receipt) -> Result<()> {
    fn assumptions(receipt: &Receipt) -> Value {
        let mut trust = receipt.dependencies["trust"].clone();
        for n in trust["native"].as_array_mut().into_iter().flatten() {
            if let Some(o) = n.as_object_mut() {
                o.retain(|k, _| !matches!(k.as_str(), "cache_hit" | "elapsed_us" | "run_us"));
            }
        }
        let uses = receipt.dependencies["uses"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|u| {
                let mut row = serde_json::Map::new();
                for k in [
                    "slot",
                    "method",
                    "kind",
                    "solver",
                    "contract",
                    "build_id",
                    "query_id",
                    "adapter_id",
                    "problem_id",
                    "binding_id",
                ] {
                    row.insert(k.to_string(), u[k].clone());
                }
                row
            })
            .collect::<Vec<_>>();
        serde_json::json!([trust, uses])
    }
    ensure!(
        first.proved == second.proved
            && first.level == second.level
            && first.policy == second.policy
            && assumptions(first) == assumptions(second),
        "replay conclusion or trust changed"
    );
    for k in ["binding_id", "statement_id", "proof_id", "toolchain_id"] {
        ensure!(
            first.toolchain[k] == second.toolchain[k],
            "replay {k} changed"
        );
    }
    Ok(())
}
