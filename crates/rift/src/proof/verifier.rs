use crate::runtime::process::capture;
use anyhow::{Context, Result, bail, ensure};
use rift_core::ArtifactId;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::process::Command;
use tokio::sync::Mutex;

const LEAN_COMMIT: &str = "797c613eb9b6d4ec95db23e3e00af9ac6657f24b";
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CANDIDATE: usize = 256 * 1024;
const MAX_VALUE: u64 = 32 * 1024 * 1024;
const MAX_PACKAGE_DEPTH: usize = 4096;
const MAX_PACKAGE_ITEMS: usize = 4_000_000;
const MAX_PACKAGE_NATURAL_DIGITS: usize = 16_384;
const MODEL_SOURCE: &[u8] = include_bytes!("../../../../proof-lean/RIFTProof/Model.lean");
const WIRE_SOURCE: &[u8] = include_bytes!("../../../../proof-lean/RIFTProof/Wire.lean");
const WITNESS_SOURCE: &[u8] = include_bytes!("../../../../proof-lean/RIFTProof/Witness.lean");
const PACKED_SOURCE: &[u8] = include_bytes!("../../../../proof-lean/RIFTProof/PackedModel.lean");
const SLICE_SOURCE: &[u8] = include_bytes!("../../../../proof-lean/RIFTProof/Slice.lean");
const LAKE_LOCK: &[u8] = include_bytes!("../../../../proof-lean/lake-manifest.json");
const ELABORATE: &str = include_str!("../../../../proof-lean/VerifierElaborate.lean");
const REPLAY: &str = include_str!("../../../../proof-lean/VerifierReplay.lean");
const ALLOWED_AXIOMS: &[&str] = &["propext", "Classical.choice", "Quot.sound"];

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Verified,
    Disproved,
    Unknown(String),
}

#[derive(Debug, Default, Serialize)]
pub(super) struct VerificationTiming {
    pub target_compile_ms: Option<u64>,
    pub elaboration_ms: Option<u64>,
    pub kernel_replay_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub(super) struct SharedBuild {
    pub source_hash: ArtifactId,
    pub source_bytes: usize,
    pub olean_bytes: u64,
    pub cache_hit: bool,
    pub wall_ms: u64,
    #[serde(skip)]
    pub artifact: PathBuf,
}

#[derive(Clone, Debug)]
pub(crate) struct LeanVerifier {
    bwrap: PathBuf,
    prefix: PathBuf,
    lean: PathBuf,
    lean_path: Vec<PathBuf>,
    library: Arc<tempfile::TempDir>,
    shared: Arc<Mutex<HashMap<String, ArtifactId>>>,
}

impl LeanVerifier {
    pub(crate) async fn check_dependencies(project: &Path) -> Result<Self> {
        ensure!(
            cfg!(target_os = "linux"),
            "Lean proof verification requires Linux Bubblewrap"
        );
        let project = project
            .canonicalize()
            .context("locate the pinned Lean project")?;
        let trusted_sources: &[(&str, &[u8])] = &[
            (
                "lean-toolchain",
                include_bytes!("../../../../proof-lean/lean-toolchain"),
            ),
            (
                "lakefile.toml",
                include_bytes!("../../../../proof-lean/lakefile.toml"),
            ),
            ("lake-manifest.json", LAKE_LOCK),
            ("RIFTProof/Model.lean", MODEL_SOURCE),
            ("RIFTProof/Wire.lean", WIRE_SOURCE),
            ("RIFTProof/Witness.lean", WITNESS_SOURCE),
            ("RIFTProof/PackedModel.lean", PACKED_SOURCE),
            ("RIFTProof/Slice.lean", SLICE_SOURCE),
        ];
        for &(relative, trusted) in trusted_sources {
            let source = fs::read(project.join(relative))
                .with_context(|| format!("read trusted {relative}"))?;
            ensure!(source == trusted, "{relative} differs from the RIFT build");
        }
        let bwrap = env::var_os("PATH")
            .into_iter()
            .flat_map(|path| env::split_paths(&path).collect::<Vec<_>>())
            .map(|dir| dir.join("bwrap"))
            .find(|path| path.is_file())
            .context("Bubblewrap (bwrap) is missing from PATH")?
            .canonicalize()?;
        let locked_imports = check_lake_packages(&project).await?;

        let prefix = lake_env(&project, &["lean", "--print-prefix"]).await?;
        let prefix = Path::new(prefix.trim())
            .canonicalize()
            .context("locate the Lean toolchain")?;
        let lean = prefix.join("bin/lean");
        let imports = lake_env(&project, &["printenv", "LEAN_PATH"]).await?;
        let mut lean_path = Vec::new();
        let local_build = project.join(".lake/build/lib/lean");
        for path in env::split_paths(imports.trim()).filter(|path| path.is_dir()) {
            let canonical = path.canonicalize()?;
            if canonical == local_build {
                continue;
            }
            ensure!(
                locked_imports.contains(&canonical) || canonical == prefix.join("lib/lean"),
                "unexpected Lean import directory {}",
                canonical.display()
            );
            lean_path.push(canonical);
        }
        let library = Arc::new(tempfile::tempdir().context("stage the protected Lean library")?);
        let mut verifier = Self {
            bwrap,
            prefix,
            lean,
            lean_path,
            library,
            shared: Arc::default(),
        };
        let mut command = verifier.sandbox()?;
        command.args([
            "--remount-ro",
            "/",
            "--",
            "/toolchain/bin/lean",
            "--githash",
        ]);
        let version =
            checked_output(command, "launch Lean in the isolated verification sandbox").await?;
        ensure!(
            version.trim() == LEAN_COMMIT,
            "unexpected Lean revision: {}",
            version.trim()
        );
        verifier.compile_library().await?;
        verifier
            .lean_path
            .insert(0, verifier.library.path().to_owned());
        Ok(verifier)
    }

    async fn compile_library(&self) -> Result<()> {
        let library = self.library.path();
        fs::create_dir(library.join("RIFTProof"))?;
        for (module, source) in [
            ("Model", MODEL_SOURCE),
            ("Wire", WIRE_SOURCE),
            ("Witness", WITNESS_SOURCE),
            ("PackedModel", PACKED_SOURCE),
            ("Slice", SLICE_SOURCE),
        ] {
            let input = format!("RIFTProof/{module}.lean");
            fs::write(library.join(&input), source)?;
            let mut compile = self.sandbox()?;
            mount(&mut compile, "--bind", library, "/target");
            lean_command(&mut compile).args(["-o", &format!("RIFTProof/{module}.olean"), &input]);
            checked_output(
                compile,
                &format!("compile the protected RIFTProof.{module}"),
            )
            .await?;
        }
        Ok(())
    }

    pub(crate) fn lean(&self) -> &Path {
        &self.lean
    }

    pub(crate) fn lean_path(&self) -> &[PathBuf] {
        &self.lean_path
    }

    /// The only reusable .olean files are produced during this verifier's lifetime.
    /// Its read-only import directory belongs to the pinned Lean and library snapshot.
    pub(super) async fn compile_shared(
        &self,
        module: &str,
        source: &str,
        timeout: Duration,
    ) -> Result<SharedBuild> {
        let started = Instant::now();
        ensure!(
            module.starts_with("RIFTModel_")
                && module
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_'),
            "invalid protected model module name"
        );
        let hash = ArtifactId::of(source.as_bytes());
        let artifact = self.library.path().join(format!("{module}.olean"));
        let (cache_hit, olean_bytes) = tokio::time::timeout(timeout, async {
            let mut entries = self.shared.lock().await;
            if let Some(existing) = entries.get(module) {
                ensure!(*existing == hash, "protected model cache identity mismatch");
                return Ok::<_, anyhow::Error>((true, artifact.metadata()?.len()));
            }
            let staging = tempfile::tempdir().context("stage a protected shared model")?;
            let file = format!("{module}.lean");
            let compiled = format!("{module}.olean");
            fs::write(staging.path().join(&file), source)?;
            let mut command = self.sandbox()?;
            mount(&mut command, "--bind", staging.path(), "/target");
            target_lean_command(&mut command, true).args(["-o", &compiled, &file]);
            let (status, stdout, stderr) = capture(command, timeout).await?;
            ensure!(
                status.success(),
                "compile shared exact model: {}",
                diagnostic(status, &stdout, &stderr)
            );
            let mut input = fs::File::open(staging.path().join(compiled))?;
            let mut stored = tempfile::NamedTempFile::new_in(self.library.path())?;
            let size = std::io::copy(&mut input, stored.as_file_mut())?;
            ensure!(size > 0 && size <= MAX_VALUE, "invalid compiled model size");
            stored.persist_noclobber(&artifact)?;
            entries.insert(module.to_owned(), hash);
            Ok((false, size))
        })
        .await
        .context("shared exact model compilation exceeded its deadline")??;
        Ok(SharedBuild {
            source_hash: hash,
            source_bytes: source.len(),
            olean_bytes,
            cache_hit,
            wall_ms: started.elapsed().as_millis() as u64,
            artifact,
        })
    }

    pub(super) async fn compile_claim_root(
        &self,
        source: &str,
        timeout: Duration,
    ) -> Result<(u64, u64)> {
        let started = Instant::now();
        let stage = tempfile::tempdir()?;
        fs::write(stage.path().join("RIFTTarget.lean"), source)?;
        let mut command = self.sandbox()?;
        mount(&mut command, "--bind", stage.path(), "/target");
        lean_command(&mut command).args(["-o", "RIFTTarget.olean", "RIFTTarget.lean"]);
        let (status, stdout, stderr) = tokio::time::timeout(timeout, capture(command, timeout))
            .await
            .context("claim target compilation timed out")??;
        ensure!(
            status.success(),
            "compile claim target: {}",
            diagnostic(status, &stdout, &stderr),
        );
        Ok((
            started.elapsed().as_millis() as u64,
            stage.path().join("RIFTTarget.olean").metadata()?.len(),
        ))
    }

    pub(crate) async fn verify(
        &self,
        protected_target: &str,
        candidate: &[u8],
        timeout: Duration,
    ) -> Result<Verdict> {
        self.verify_timed(protected_target, candidate, timeout, None)
            .await
            .0
    }

    pub(super) async fn verify_timed(
        &self,
        protected_target: &str,
        candidate: &[u8],
        timeout: Duration,
        archive: Option<&Path>,
    ) -> (Result<Verdict>, VerificationTiming) {
        let mut timing = VerificationTiming::default();
        let result = match tokio::time::timeout(
            timeout,
            self.verify_inner(protected_target, candidate, timeout, &mut timing, archive),
        )
        .await
        {
            Ok(outcome) => outcome,
            Err(_) => Ok(Verdict::Unknown(
                "Lean verification exceeded the task deadline".into(),
            )),
        };
        (result, timing)
    }

    async fn verify_inner(
        &self,
        protected_target: &str,
        candidate: &[u8],
        timeout: Duration,
        timing: &mut VerificationTiming,
        archive: Option<&Path>,
    ) -> Result<Verdict> {
        let staging = tempfile::tempdir().context("create private verification staging")?;
        self.verify_staged(
            staging.path(),
            protected_target,
            candidate,
            timeout,
            timing,
            archive,
        )
        .await
    }

    async fn verify_staged(
        &self,
        staging: &Path,
        protected_target: &str,
        candidate: &[u8],
        timeout: Duration,
        timing: &mut VerificationTiming,
        archive: Option<&Path>,
    ) -> Result<Verdict> {
        let (polarity, term) = match parse_candidate(candidate) {
            Ok(candidate) => candidate,
            Err(error) => return Ok(Verdict::Unknown(error.to_string())),
        };
        let trusted = staging.join("target");
        let packed = protected_target
            .lines()
            .take(3)
            .any(|line| line == "import RIFTProof.PackedModel");
        fs::create_dir(&trusted)?;
        fs::write(trusted.join("RIFTTarget.lean"), protected_target)?;
        fs::write(
            trusted.join("Elaborate.lean"),
            format!("{ELABORATE}\n#rift_export {polarity}\n"),
        )?;
        fs::write(trusted.join("Replay.lean"), REPLAY)?;
        let source = staging.join("Candidate.term");
        fs::write(&source, term)?;
        let export = staging.join("export.json");
        fs::File::create(&export)?;

        let mut compile = self.sandbox()?;
        mount(&mut compile, "--bind", &trusted, "/target");
        target_lean_command(&mut compile, packed).args([
            "-o",
            "RIFTTarget.olean",
            "RIFTTarget.lean",
        ]);
        let started = Instant::now();
        let compiled = capture(compile, timeout).await;
        timing.target_compile_ms = Some(started.elapsed().as_millis() as u64);
        let (status, stdout, stderr) = compiled?;
        ensure!(
            status.success(),
            "compile the protected Lean target: {}",
            diagnostic(status, &stdout, &stderr)
        );

        let mut elaborate = self.sandbox()?;
        mount(&mut elaborate, "--ro-bind", &trusted, "/target");
        mount(
            &mut elaborate,
            "--ro-bind",
            &source,
            "/input/Candidate.term",
        );
        mount(&mut elaborate, "--bind", &export, "/output/value.json");
        target_lean_command(&mut elaborate, packed).arg("Elaborate.lean");
        let started = Instant::now();
        let elaborated = capture(elaborate, timeout).await;
        timing.elaboration_ms = Some(started.elapsed().as_millis() as u64);
        let (status, stdout, stderr) = elaborated?;
        if !status.success() {
            return Ok(Verdict::Unknown(format!(
                "candidate elaboration failed: {}",
                diagnostic(status, &stdout, &stderr)
            )));
        }
        let value = match read_artifact(&export, MAX_VALUE) {
            Ok(bytes) if !bytes.is_empty() => bytes,
            Ok(_) => {
                return Ok(Verdict::Unknown(
                    "the candidate exported no proof dependency package".into(),
                ));
            }
            Err(error) => {
                return Ok(Verdict::Unknown(format!(
                    "invalid exported proof dependency package: {error:#}"
                )));
            }
        };

        let started = Instant::now();
        let replayed = self
            .replay_package(&trusted, polarity, &value, timeout, packed, archive)
            .await;
        timing.kernel_replay_ms = Some(started.elapsed().as_millis() as u64);
        replayed
    }

    async fn replay_package(
        &self,
        trusted: &Path,
        polarity: &str,
        value: &[u8],
        timeout: Duration,
        packed: bool,
        archive: Option<&Path>,
    ) -> Result<Verdict> {
        if let Err(error) = check_package_shape(value) {
            return Ok(Verdict::Unknown(format!(
                "invalid exported proof dependency package: {error}"
            )));
        }
        // Give the replay sandbox a new read-only snapshot of untrusted data.
        let staging = tempfile::tempdir().context("stage the independent kernel replay")?;
        let snapshot = staging.path().join("value.json");
        fs::write(&snapshot, value)?;
        if let Some(directory) = archive {
            super::write_file(&directory.join("proof-wire-v2.json"), value)
                .context("archive the dependency package submitted for kernel replay")?;
        }
        let result = staging.path().join("receipt.json");
        fs::File::create(&result)?;
        let mut replay = self.sandbox()?;
        mount(&mut replay, "--ro-bind", trusted, "/target");
        mount(&mut replay, "--ro-bind", &snapshot, "/input/value.json");
        mount(&mut replay, "--bind", &result, "/result/verified.json");
        target_lean_command(&mut replay, packed).args(["--run", "Replay.lean", polarity]);
        let (status, stdout, stderr) = capture(replay, timeout).await?;
        if let Some(directory) = archive {
            super::write_file(&directory.join("kernel-stdout.log"), stdout.as_bytes())?;
            super::write_file(&directory.join("kernel-stderr.log"), stderr.as_bytes())?;
        }
        if !status.success() {
            return Ok(Verdict::Unknown(format!(
                "independent kernel replay rejected candidate: {}",
                diagnostic(status, &stdout, &stderr)
            )));
        }
        let receipt_bytes = read_artifact(&result, 4096)?;
        let receipt: Receipt = serde_json::from_slice(&receipt_bytes)
            .context("parse the independent kernel verification receipt")?;
        ensure!(
            receipt.schema == 1
                && receipt.polarity == polarity
                && receipt
                    .axioms
                    .iter()
                    .all(|name| ALLOWED_AXIOMS.contains(&name.as_str())),
            "invalid kernel verification receipt"
        );
        if let Some(directory) = archive {
            super::write_file(&directory.join("kernel-receipt.json"), &receipt_bytes)
                .context("archive the independent kernel receipt")?;
        }
        Ok(if polarity == "verified" {
            Verdict::Verified
        } else {
            Verdict::Disproved
        })
    }

    fn sandbox(&self) -> Result<Command> {
        let mut command = Command::new(&self.bwrap);
        command.env_clear();
        command.args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--remount-ro",
            "/proc",
            "--dir",
            "/target",
            "--setenv",
            "HOME",
            "/nonexistent",
            "--setenv",
            "PATH",
            "/toolchain/bin",
            "--setenv",
            "LEAN_SYSROOT",
            "/toolchain",
            "--chdir",
            "/target",
        ]);
        for library in [
            "/lib",
            "/lib64",
            "/usr/lib",
            "/usr/lib64",
            "/etc/ld.so.cache",
        ] {
            mount(&mut command, "--ro-bind-try", Path::new(library), library);
        }
        mount(&mut command, "--ro-bind", &self.prefix, "/toolchain");
        let mut paths = vec![PathBuf::from("/target")];
        for (index, host) in self.lean_path.iter().enumerate() {
            let guest = format!("/libraries/{index}");
            mount(&mut command, "--ro-bind", host, &guest);
            paths.push(guest.into());
        }
        command
            .args(["--setenv", "LEAN_PATH"])
            .arg(env::join_paths(paths)?);
        // Cap files even if candidate metaprograms write directly to the export mount.
        unsafe {
            command.pre_exec(|| {
                rustix::process::setrlimit(
                    rustix::process::Resource::Fsize,
                    rustix::process::Rlimit {
                        current: Some(MAX_VALUE),
                        maximum: Some(MAX_VALUE),
                    },
                )?;
                Ok(())
            });
        }
        Ok(command)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u32,
    polarity: String,
    axioms: Vec<String>,
}

#[derive(Deserialize)]
struct LakeLock {
    packages: Vec<LockedPackage>,
}

#[derive(Deserialize)]
struct LockedPackage {
    name: String,
    rev: String,
}

async fn check_lake_packages(project: &Path) -> Result<Vec<PathBuf>> {
    let lock: LakeLock =
        serde_json::from_slice(LAKE_LOCK).context("read the pinned Lake manifest")?;
    let packages = project.join(".lake/packages");
    let mut paths = Vec::new();
    for package in lock.packages {
        let root = packages
            .join(&package.name)
            .canonicalize()
            .with_context(|| {
                format!(
                    "locate Lean package {} (run lake update first)",
                    package.name
                )
            })?;
        let mut revision = Command::new("git");
        revision.current_dir(&root).args(["rev-parse", "HEAD"]);
        let revision = checked_output(revision, "read the installed Lean package revision").await?;
        ensure!(
            revision.trim() == package.rev,
            "unexpected revision for Lean package {}: {}",
            package.name,
            revision.trim()
        );
        let mut status = Command::new("git");
        status
            .current_dir(&root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args(["status", "--porcelain", "--untracked-files=no"]);
        let status = checked_output(status, "check tracked Lean package source files").await?;
        ensure!(
            status.is_empty(),
            "tracked files changed in Lean package {}",
            package.name
        );
        let built = root.join(".lake/build/lib/lean");
        if built.is_dir() {
            paths.push(built.canonicalize()?);
        }
    }
    Ok(paths)
}

fn mount(command: &mut Command, option: &str, host: &Path, guest: &str) {
    command.arg(option).arg(host).arg(guest);
}

fn lean_command(command: &mut Command) -> &mut Command {
    command.args([
        "--remount-ro",
        "/",
        "--",
        "/toolchain/bin/lean",
        "-j1",
        "-M2048",
    ])
}

fn target_lean_command(command: &mut Command, packed: bool) -> &mut Command {
    let command = lean_command(command);
    if packed {
        // Closed generated lists need more thread stack; the heap and deadline are unchanged.
        command.args(["-s", "65536"]);
    }
    command
}

async fn lake_env(project: &Path, args: &[&str]) -> Result<String> {
    let mut command = Command::new("lake");
    command
        .current_dir(project)
        .env_remove("LEAN_PATH")
        .env_remove("LEAN_SYSROOT");
    command.arg("env").args(args);
    checked_output(command, "discover the pinned Lean toolchain with lake env").await
}

async fn checked_output(command: Command, context: &str) -> Result<String> {
    let (status, stdout, stderr) = capture(command, DISCOVERY_TIMEOUT)
        .await
        .with_context(|| context.to_owned())?;
    ensure!(
        status.success(),
        "{context}: {}",
        diagnostic(status, &stdout, &stderr)
    );
    Ok(stdout)
}

fn diagnostic(status: ExitStatus, stdout: &str, stderr: &str) -> String {
    let text = stderr.trim();
    if text.is_empty() {
        format!("{status} {}", stdout.trim())
    } else {
        format!("{status} {text}")
    }
}

fn parse_candidate(candidate: &[u8]) -> Result<(&'static str, &str)> {
    ensure!(
        candidate.len() <= MAX_CANDIDATE,
        "candidate source exceeds {MAX_CANDIDATE} bytes"
    );
    let text = std::str::from_utf8(candidate).context("candidate source is not UTF-8")?;
    let (header, term) = text
        .split_once('\n')
        .context("candidate needs a polarity line and a Lean term")?;
    let polarity = match header.trim() {
        "verified" | "-- verified" => "verified",
        "disproved" | "-- disproved" => "disproved",
        _ => bail!("candidate first line must be -- verified or -- disproved"),
    };
    ensure!(!term.trim().is_empty(), "candidate proof term is empty");
    Ok((polarity, term))
}

/// Bound the untrusted JSON before handing this same snapshot to Lean's parser.
/// The wire uses only strings, containers and natural literals.
fn check_package_shape(value: &[u8]) -> Result<()> {
    ensure!(
        value.len() as u64 <= MAX_VALUE,
        "proof package byte limit exceeded"
    );
    let mut depth = 0usize;
    let mut items = 0usize;
    let mut digits = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for &byte in value {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            continue;
        }
        if byte.is_ascii_digit() {
            digits += 1;
            ensure!(
                digits <= MAX_PACKAGE_NATURAL_DIGITS,
                "proof package natural literal limit exceeded"
            );
            continue;
        }
        digits = 0;
        match byte {
            b'"' => quoted = true,
            b'{' | b'[' => {
                depth += 1;
                items += 1;
                ensure!(
                    depth <= MAX_PACKAGE_DEPTH,
                    "proof package JSON depth limit exceeded"
                );
            }
            b'}' | b']' => {
                ensure!(depth != 0, "unbalanced proof package JSON");
                depth -= 1;
            }
            b',' => items += 1,
            b':' | b' ' | b'\t' | b'\r' | b'\n' => {}
            _ => bail!("invalid token in proof package JSON"),
        }
        ensure!(
            items <= MAX_PACKAGE_ITEMS,
            "proof package JSON item limit exceeded"
        );
    }
    ensure!(depth == 0 && !quoted, "unterminated proof package JSON");
    Ok(())
}

fn read_artifact(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use rustix::fs::{Mode, OFlags, open};
    let descriptor = open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = fs::File::from(descriptor);
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "invalid verification artifact size or file type"
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "verification artifact exceeds {limit} bytes"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_has_a_polarity_and_a_bounded_utf8_body() {
        assert_eq!(
            parse_candidate(b"-- verified\r\nby trivial\n").unwrap(),
            ("verified", "by trivial\n")
        );
        for bad in [
            b"verified".as_slice(),
            b"-- yes\nby trivial",
            b"disproved\n ",
            &[0xff],
        ] {
            assert!(parse_candidate(bad).is_err());
        }
        assert!(parse_candidate(&vec![b'x'; MAX_CANDIDATE + 1]).is_err());
    }

    #[test]
    fn verification_artifacts_obey_the_byte_limit() -> Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        file.as_file().set_len(128)?;
        assert_eq!(read_artifact(file.path(), 128)?.len(), 128);
        assert!(read_artifact(file.path(), 127).is_err());
        Ok(())
    }

    #[test]
    fn proof_package_json_has_bounded_shape() -> Result<()> {
        check_package_shape(br#"{"text":"{[,]}", "escaped":"\"","number":120}"#)?;
        let over_depth = vec![b'['; MAX_PACKAGE_DEPTH + 1];
        assert!(
            check_package_shape(&over_depth)
                .unwrap_err()
                .to_string()
                .contains("depth limit")
        );
        let over_items = vec![b','; MAX_PACKAGE_ITEMS + 1];
        assert!(
            check_package_shape(&over_items)
                .unwrap_err()
                .to_string()
                .contains("item limit")
        );
        let over_digits = vec![b'1'; MAX_PACKAGE_NATURAL_DIGITS + 1];
        assert!(
            check_package_shape(&over_digits)
                .unwrap_err()
                .to_string()
                .contains("literal limit")
        );
        assert!(check_package_shape(b"[1e100]").is_err());
        assert!(check_package_shape(b"[[123]").is_err());
        Ok(())
    }

    fn model(bound: u8) -> String {
        format!(
            r#"
import RIFTProof.Model
namespace Rift.Target
def column : Variable := {{ lower := some 0, upper := none, integer := true }}
def row : Row := {{ lower := some 4, upper := none, entries := [(0, 1)] }}
def model : Mip := {{ columns := [column], rows := [row], objective := [(0, 1)], offset := 0, sense := .minimize }}
def bound : ℚ := {bound}
def Verified : Prop := model.ValidLowerBound bound
def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)
end Rift.Target
"#
        )
    }

    const VALID: &str = r#"-- verified
by
  intro x hx
  have bounds := hx.2 Rift.Target.row (by simp [Rift.Target.model])
  have h : (4 : ℝ) ≤ x 0 := by
    simpa [Rift.Target.row, Rift.InBounds, Rift.Activity] using bounds.1
  change ((Rift.Target.bound : ℚ) : ℝ) ≤ Rift.Target.model.CanonicalObjective x
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity] <;> linarith
"#;

    const COUNTEREXAMPLE: &str = r#"-- disproved
by
  refine ⟨fun _ => 4, ?_, ?_⟩
  · constructor
    · intro i col hcol
      have hzero : i = 0 := by
        cases i with
        | zero => rfl
        | succ i => simp [Rift.Target.model] at hcol
      subst i
      simp [Rift.Target.model] at hcol
      subst col
      constructor
      · norm_num [Rift.Target.column, Rift.InBounds]
      · intro _
        exact ⟨4, by norm_num⟩
    · intro row hrow
      simp [Rift.Target.model] at hrow
      subst row
      norm_num [Rift.Target.row, Rift.InBounds, Rift.Activity]
  · norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity]
"#;

    async fn test_verifier() -> Result<LeanVerifier> {
        let project = env::var_os("RIFT_TEST_LEAN_PROJECT").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proof-lean"),
            PathBuf::from,
        );
        LeanVerifier::check_dependencies(&project).await
    }

    #[tokio::test]
    #[ignore = "requires the pinned Lean project and working Linux Bubblewrap"]
    async fn kernel_verifies_dual_bounds_and_rejects_invalid_candidates() -> Result<()> {
        let verifier = test_verifier().await?;
        let timeout = Duration::from_secs(30);
        for bound in [3, 4] {
            assert_eq!(
                verifier
                    .verify(&model(bound), VALID.as_bytes(), timeout)
                    .await?,
                Verdict::Verified
            );
        }
        let wrong = model(5);
        assert_eq!(
            verifier
                .verify(&wrong, COUNTEREXAMPLE.as_bytes(), timeout)
                .await?,
            Verdict::Disproved
        );
        for rejected in [
            VALID.as_bytes(),
            b"-- verified\nby sorry\n",
            b"-- disproved\nby admit\n",
            b"-- verified\nby native_decide\n",
            b"-- verified\nby exact True.intro\n",
            b"-- verified\nby trivial\naxiom injected : False\n",
        ] {
            let result = verifier.verify(&wrong, rejected, timeout).await?;
            assert!(
                matches!(result, Verdict::Unknown(_)),
                "unexpected result: {result:?}"
            );
        }
        let tainted = format!(
            "{wrong}\naxiom injected : Rift.Target.Verified\n\
            theorem indirect : Rift.Target.Verified := injected\n"
        );
        for term in [
            b"-- verified\ninjected\n".as_slice(),
            b"-- verified\nindirect\n",
        ] {
            let result = verifier.verify(&tainted, term, timeout).await?;
            assert!(
                matches!(&result, Verdict::Unknown(text) if text.contains("disallowed axiom injected")),
                "unexpected result for a dependency on an unapproved axiom: {result:?}"
            );
        }
        let result = verifier
            .verify(&wrong, COUNTEREXAMPLE.as_bytes(), Duration::ZERO)
            .await?;
        assert!(matches!(result, Verdict::Unknown(text) if text.contains("deadline")));
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires the pinned Lean project and working Linux Bubblewrap"]
    async fn kernel_rejects_forged_elaborator_output() -> Result<()> {
        let forged = r#"-- verified
by
  run_tac
    let wrongType := (Rift.ProofWire.encode (Lean.mkConst `True.intro)).toOption.getD ""
    liftM <| IO.FS.writeFile "/output/value.json" wrongType
    liftM <| IO.Process.exit (α := Unit) 0
"#;
        let result = test_verifier()
            .await?
            .verify(&model(5), forged.as_bytes(), Duration::from_secs(30))
            .await?;
        assert!(
            matches!(&result, Verdict::Unknown(text) if text.contains("independent kernel replay rejected candidate")),
            "unexpected result for forged elaborator output: {result:?}"
        );
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires the pinned Lean project and working Linux Bubblewrap"]
    async fn kernel_rechecks_proof_dependency_packages() -> Result<()> {
        let verifier = test_verifier().await?;
        let timeout = Duration::from_secs(30);
        let staging = tempfile::tempdir()?;
        let archive = tempfile::tempdir()?;
        let target = model(5);
        let omega = COUNTEREXAMPLE.replace(
            r#"        cases i with
        | zero => rfl
        | succ i => simp [Rift.Target.model] at hcol"#,
            r#"        obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hcol
        have hsize : i < 1 := by simpa [Rift.Target.model] using hi
        omega"#,
        );
        assert_eq!(
            verifier
                .verify_staged(
                    staging.path(),
                    &target,
                    omega.as_bytes(),
                    timeout,
                    &mut VerificationTiming::default(),
                    Some(archive.path()),
                )
                .await?,
            Verdict::Disproved
        );
        let trusted = staging.path().join("target");
        let saved_wire = fs::read(archive.path().join("proof-wire-v2.json"))?;
        assert_eq!(saved_wire, fs::read(staging.path().join("export.json"))?);
        let receipt: Receipt =
            serde_json::from_slice(&fs::read(archive.path().join("kernel-receipt.json"))?)?;
        assert_eq!(receipt.polarity, "disproved");
        let package: serde_json::Value = serde_json::from_slice(&read_artifact(
            &staging.path().join("export.json"),
            MAX_VALUE,
        )?)?;
        let dependencies = package["declarations"]
            .as_array()
            .context("expected proof dependency declarations")?;
        assert!(
            !dependencies.is_empty(),
            "omega should export a private declaration"
        );

        let mut missing = package.clone();
        missing["declarations"] = serde_json::json!([]);
        let result = verifier
            .replay_package(
                &trusted,
                "disproved",
                &serde_json::to_vec(&missing)?,
                timeout,
                false,
                None,
            )
            .await?;
        assert!(
            matches!(&result, Verdict::Unknown(detail) if detail.contains("dependency")),
            "unexpected result for missing declarations: {result:?}"
        );

        let unrelated = tempfile::tempdir()?;
        assert_eq!(
            verifier
                .verify_staged(
                    unrelated.path(),
                    "import RIFTProof.Model\ndef Rift.Target.Verified : Prop := True\n",
                    b"-- verified\nTrue.intro\n",
                    timeout,
                    &mut VerificationTiming::default(),
                    None,
                )
                .await?,
            Verdict::Verified
        );
        let unrelated_package: serde_json::Value = serde_json::from_slice(&read_artifact(
            &unrelated.path().join("export.json"),
            MAX_VALUE,
        )?)?;
        let mut altered = package.clone();
        altered["declarations"][0]["value"] = unrelated_package["root"].clone();
        let result = verifier
            .replay_package(
                &trusted,
                "disproved",
                &serde_json::to_vec(&altered)?,
                timeout,
                false,
                None,
            )
            .await?;
        assert!(
            matches!(&result, Verdict::Unknown(detail) if detail.contains("kernel")),
            "unexpected result for an altered declaration: {result:?}"
        );

        let result = verifier
            .replay_package(
                &trusted,
                "disproved",
                &serde_json::to_vec(&unrelated_package)?,
                timeout,
                false,
                None,
            )
            .await?;
        assert!(
            matches!(&result, Verdict::Unknown(detail) if detail.contains("protected target")),
            "unexpected result for an unrelated proof: {result:?}"
        );

        let mut oversized = package;
        let mut small_declaration = oversized["declarations"][0].clone();
        for field in ["type", "value"] {
            small_declaration[field] = unrelated_package["root"].clone();
        }
        let repeated = vec![small_declaration; 257];
        oversized["declarations"] = serde_json::Value::Array(repeated);
        let result = verifier
            .replay_package(
                &trusted,
                "disproved",
                &serde_json::to_vec(&oversized)?,
                timeout,
                false,
                None,
            )
            .await?;
        assert!(
            matches!(&result, Verdict::Unknown(detail) if detail.contains("dependency limit")),
            "unexpected result for an oversized dependency package: {result:?}"
        );
        Ok(())
    }
}
