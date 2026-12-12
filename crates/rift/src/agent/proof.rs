use super::{
    adaptive::{id, text_input},
    auth::Installation,
    codex::Client,
    environment::{inline, string},
    observer::{DISABLED_FEATURES, verify_disabled_tools},
};
use crate::runtime::resources::{Resources, Role};
use anyhow::{Context, Result, ensure};
use rustix::fs::{Mode, OFlags, open, openat};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs::{self, DirBuilder, File},
    io::Read,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{process::Command, time::Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const PROFILE: &str = "rift-proof";
const PROMPT: &str = include_str!("../../../../prompts/proof.md");
const MAX_CANDIDATE_BYTES: usize = 256 * 1024;
pub(super) const ISOLATION_MARKER: &str = ".isolation";
const ISOLATION_BYTES: &[u8] = b"RIFT private proof filesystem probe\n";

#[derive(Clone, Debug)]
pub struct ProofSandbox {
    pub root: PathBuf,
    pub adaptive_workspace: PathBuf,
    pub adaptive_transcript: PathBuf,
    pub evidence_root: PathBuf,
    pub lean: PathBuf,
    pub lean_path: Vec<PathBuf>,
}

impl ProofSandbox {
    pub fn prepare(&self) -> Result<()> {
        ensure!(
            cfg!(target_os = "linux"),
            "RIFT Proof Agent requires Linux sandbox support"
        );
        ensure!(self.root.is_absolute(), "proof root must be absolute");
        let adaptive = canonical_dir(&self.adaptive_workspace)?;
        ensure!(
            !self.root.starts_with(&adaptive) && !adaptive.starts_with(&self.root),
            "proof and Adaptive workspaces overlap"
        );
        let evidence = canonical_dir(&self.evidence_root)?;
        ensure!(
            !self.root.starts_with(&evidence) && !evidence.starts_with(self.work()),
            "proof working directory overlaps the evidence archive"
        );
        ensure!(
            self.adaptive_transcript.is_absolute(),
            "Adaptive transcript path must be absolute"
        );
        let lean = self
            .lean
            .canonicalize()
            .context("locate the pinned Lean executable")?;
        let metadata = lean.metadata()?;
        ensure!(
            metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
            "the pinned Lean executable must be an executable file"
        );
        for directory in &self.lean_path {
            canonical_dir(directory)?;
        }
        for path in [
            &self.root,
            &self.root.join("work"),
            &self.root.join("tasks"),
        ] {
            if !path.exists() {
                DirBuilder::new().mode(0o700).create(path)?;
            }
            ensure!(
                canonical_dir(path)? == *path,
                "proof directory must have a canonical path: {}",
                path.display()
            );
        }
        let marker = self.root.join(ISOLATION_MARKER);
        if !marker.exists() {
            fs::write(marker, ISOLATION_BYTES)?;
        }
        let prompt = self.root.join("prompt.md");
        if !prompt.exists() {
            fs::write(prompt, PROMPT)?;
        }
        Ok(())
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    fn paths(&self) -> Result<Self> {
        let transcript = self
            .adaptive_transcript
            .canonicalize()
            .context("locate Adaptive transcript")?;
        ensure!(
            transcript.is_file(),
            "Adaptive transcript must be a regular file"
        );
        Ok(Self {
            root: canonical_dir(&self.root)?,
            adaptive_workspace: canonical_dir(&self.adaptive_workspace)?,
            adaptive_transcript: transcript,
            evidence_root: canonical_dir(&self.evidence_root)?,
            lean: self.lean.canonicalize()?,
            lean_path: self
                .lean_path
                .iter()
                .map(|path| canonical_dir(path))
                .collect::<Result<_>>()?,
        })
    }
}

fn canonical_dir(path: &Path) -> Result<PathBuf> {
    let canonical = path
        .canonicalize()
        .with_context(|| format!("locate {}", path.display()))?;
    ensure!(
        canonical.is_dir(),
        "{} must be a directory",
        canonical.display()
    );
    Ok(canonical)
}

pub enum Attempt {
    Candidate(Vec<u8>),
    Witness(Vec<u8>),
    Unknown,
    Cancelled,
}

#[derive(Clone, Copy)]
pub enum Submission {
    LeanOrWitness,
    CompactLean,
}

pub struct ProofAgent {
    install: Installation,
    resources: Arc<Resources>,
    sandbox: ProofSandbox,
    access: BTreeMap<String, &'static str>,
    environment: BTreeMap<String, String>,
    model: Option<String>,
    effort: String,
    cpus: u32,
    conversation: Option<Conversation>,
}

struct Conversation {
    client: Client,
    thread: String,
}

impl ProofAgent {
    pub async fn start(
        install: &Installation,
        resources: &Arc<Resources>,
        sandbox: ProofSandbox,
        model: Option<&str>,
        effort: &str,
        cpus: u32,
        cancel: &CancellationToken,
    ) -> Result<Self> {
        ensure!(cpus > 0, "proof CPU limit must be positive");
        sandbox.prepare()?;
        let sandbox = sandbox.paths()?;
        let access = filesystem_access(&sandbox, install, cancel)?;
        let environment = tool_environment(&sandbox)?;
        let mut agent = Self {
            install: install.clone(),
            resources: Arc::clone(resources),
            sandbox,
            access,
            environment,
            model: model.map(str::to_owned),
            effort: effort.to_owned(),
            cpus,
            conversation: None,
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => anyhow::bail!("proof session startup cancelled"),
            conversation = agent.open() => agent.conversation = Some(conversation?),
        }
        Ok(agent)
    }

    pub async fn attempt(
        &mut self,
        task: &impl Serialize,
        task_id: Uuid,
        deadline: Instant,
        cancel: &CancellationToken,
        submission: Submission,
    ) -> Result<Attempt> {
        if cancel.is_cancelled() {
            return Ok(Attempt::Cancelled);
        }
        if Instant::now() >= deadline {
            return Ok(Attempt::Unknown);
        }
        let work = self.sandbox.work();
        let task_name = task_id.to_string();
        let directory = work.join(&task_name);
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .context("create isolated proof attempt directory")?;
        let mut instructions = format!(
            "Proof task:\n\n```json\n{}\n```\n\nWrite the Lean candidate, if found, to {}.",
            serde_json::to_string_pretty(task)?,
            directory.join("Candidate.lean").display(),
        );
        match submission {
            Submission::LeanOrWitness => instructions.push_str(&format!(
                " To refute a bound with a complete exact primal assignment, you may instead write {}. \
                 Its JSON fields are task_id, model_hash, target_hash, objective (exact canonical value), \
                 and values (one signed integer or numerator/positive-denominator string per original column, \
                 in the order in exact-model.json). RIFT will check the witness independently in Lean. \
                 Submit one candidate format.",
                directory.join("Witness.json").display()
            )),
            Submission::CompactLean => instructions.push_str(
                " The trusted complete model module is already available on LEAN_PATH. \
                 The task includes exact information about the original objective support. \
                 You may prove Rift.Target.SliceVerified and apply Rift.Target.liftSlice to establish the original Verified goal.",
            ),
        }
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            result = tokio::time::timeout_at(deadline, self.turn(instructions)) => Some(result),
        };
        match result {
            Some(Ok(Ok(()))) => match read_candidate(&work, &task_name)? {
                Some(bytes) => Ok(Attempt::Candidate(bytes)),
                None if matches!(submission, Submission::LeanOrWitness) => match read_submission(
                    &work,
                    &task_name,
                    "Witness.json",
                    crate::proof::witness::MAX_CERTIFICATE,
                )? {
                    Some(bytes) => Ok(Attempt::Witness(bytes)),
                    None => Ok(Attempt::Unknown),
                },
                None => Ok(Attempt::Unknown),
            },
            stopped => {
                // End the whole App Server process group after an incomplete turn
                // before permitting another task to reuse the working directory.
                self.stop().await;
                match stopped {
                    None => Ok(Attempt::Cancelled),
                    Some(Err(_)) => Ok(Attempt::Unknown),
                    Some(Ok(Err(error))) => Err(error),
                    Some(Ok(Ok(()))) => unreachable!(),
                }
            }
        }
    }

    pub async fn stop(&mut self) {
        if let Some(conversation) = self.conversation.take() {
            let _ =
                tokio::time::timeout(Duration::from_millis(300), conversation.client.stop()).await;
        }
    }

    async fn open(&self) -> Result<Conversation> {
        let client = Client::start(
            self.command()?,
            &self.sandbox.root.join("transcript.jsonl"),
            &self.sandbox.root.join("stderr.log"),
            &self.resources,
            Role::Proof(self.cpus),
        )
        .await?;
        client.initialize().await?;
        self.check_isolation(&client).await?;
        let thread = client.request("thread/start", json!({
            "cwd": self.sandbox.work(), "permissions": PROFILE, "approvalPolicy": "never",
            "model": self.model, "ephemeral": true, "dynamicTools": [],
            "config": {"model_reasoning_effort": self.effort}, "developerInstructions": PROMPT,
        })).await?;
        let thread_id = id(&thread, "thread")?.to_owned();
        verify_disabled_tools(&client, &thread_id).await?;
        let model_archive = self
            .sandbox
            .root
            .join(format!("agent-model-{}.json", Uuid::new_v4()));
        let model_selection = json!({
            "thread_id": thread_id,
            "requested_model": self.model,
            "requested_reasoning_effort": self.effort,
            "selected_model": thread["model"].as_str(),
            "selected_model_provider": thread["modelProvider"].as_str(),
            "selected_reasoning_effort": thread["reasoningEffort"].as_str(),
        });
        drop(tokio::task::spawn_blocking(move || {
            if let Err(error) = crate::session::write_json(&model_archive, &model_selection) {
                eprintln!("Proof Agent model metadata: {error:#}");
            }
        }));
        Ok(Conversation {
            client,
            thread: thread_id,
        })
    }

    async fn turn(&mut self, instructions: String) -> Result<()> {
        if self.conversation.is_none() {
            self.conversation = Some(self.open().await?);
        }
        let conversation = self
            .conversation
            .as_mut()
            .context("proof session is unavailable")?;
        let response = conversation.client.request("turn/start", json!({
            "threadId": conversation.thread, "permissions": PROFILE, "input": text_input(instructions),
            "effort": self.effort,
        })).await?;
        let turn = id(&response, "turn")?;
        loop {
            let notification = conversation.client.next().await?;
            let params = notification.params;
            if params["threadId"]
                .as_str()
                .is_some_and(|thread| thread != conversation.thread)
            {
                continue;
            }
            if notification.method == "turn/completed"
                && params["turn"]["id"].as_str() == Some(turn)
            {
                ensure!(
                    params["turn"]["status"] == "completed",
                    "Codex proof turn failed: {}",
                    params["turn"]["status"]
                );
                return Ok(());
            }
        }
    }

    fn command(&self) -> Result<Command> {
        let filesystem = inline(&self.access)?;
        let environment = inline(&self.environment)?;
        let mut command = self.install.command();
        for setting in [
            format!("default_permissions={PROFILE:?}"),
            format!("permissions.{PROFILE}={{filesystem={filesystem},network={{enabled=false}}}}"),
            format!("shell_environment_policy={{inherit=\"none\",set={environment}}}"),
            "approval_policy=\"never\"".into(),
            "allow_login_shell=false".into(),
            "project_doc_max_bytes=0".into(),
            "web_search=\"disabled\"".into(),
            "mcp_servers={}".into(),
        ] {
            command.arg("-c").arg(setting);
        }
        for feature in DISABLED_FEATURES {
            command.arg("-c").arg(format!("features.{feature}=false"));
        }
        command.arg("app-server").current_dir(self.sandbox.work());
        Ok(command)
    }

    async fn check_isolation(&self, client: &Client) -> Result<()> {
        let work = self.sandbox.work();
        let canary = work.join(format!(".isolation-{}", Uuid::new_v4()));
        let script = r#"
set -efu
test -r "$1"
test -d "$2"
test ! -w "$2"
test -d "$3"
test ! -w "$3"
test -d "$4"
test ! -w "$4"
if ( : >> "$1" ) 2>/dev/null; then exit 21; fi
if ( : < "$5" ) 2>/dev/null; then exit 22; fi
printf 'proof-sandbox\n' > "$6"
"$7" --version
"#;
        let result = client.request("command/exec", json!({
            "command": ["/bin/sh", "-c", script, "rift-proof-probe",
                string(&self.sandbox.adaptive_transcript)?, string(&self.sandbox.adaptive_workspace)?,
                string(&self.sandbox.root.join("tasks"))?, string(&self.sandbox.evidence_root)?,
                string(&self.sandbox.root.join(ISOLATION_MARKER))?, string(&canary)?, string(&self.sandbox.lean)?],
            "cwd": work, "permissionProfile": PROFILE, "env": self.environment,
            "timeoutMs": 8000, "outputBytesCap": 2048,
        })).await;
        let written = fs::read(&canary);
        let _ = fs::remove_file(&canary);
        let result = result.context("run Proof Agent OS sandbox probes")?;
        ensure!(
            result["exitCode"] == 0
                && written
                    .as_deref()
                    .is_ok_and(|bytes| bytes == b"proof-sandbox\n"),
            "Proof Agent sandbox or Lean CLI probe failed: {}",
            result["stderr"]
        );
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn filesystem_access(
    sandbox: &ProofSandbox,
    install: &Installation,
    cancel: &CancellationToken,
) -> Result<BTreeMap<String, &'static str>> {
    use super::environment::{is_visible, linux, readable_paths};

    let mut access = BTreeMap::new();
    let work = sandbox.work();
    let lean_prefix = sandbox
        .lean
        .parent()
        .and_then(Path::parent)
        .context("Lean toolchain directory")?;
    let lean_stdlib = canonical_dir(&lean_prefix.join("lib/lean"))?;
    for path in [
        &sandbox.adaptive_workspace,
        &sandbox.adaptive_transcript,
        &sandbox.evidence_root,
        &sandbox.root.join("tasks"),
        &sandbox.lean,
        &lean_stdlib,
    ]
    .into_iter()
    .chain(&sandbox.lean_path)
    {
        access.insert(string(path)?, "read");
    }
    if let Some(directory) = sandbox.adaptive_transcript.parent() {
        let stderr = directory.join("stderr.log");
        if stderr.is_file() && stderr.canonicalize()? == stderr {
            access.insert(string(&stderr)?, "read");
        }
    }
    access.insert(string(install.executable())?, "read");
    linux::grant_proof_runtime(&mut access, cancel)?;
    let readable = readable_paths(&access);
    let mailbox = sandbox
        .adaptive_workspace
        .parent()
        .context("Adaptive directory")?
        .join("reports");
    for private in [
        &sandbox.root.join(ISOLATION_MARKER),
        &sandbox.root.join("transcript.jsonl"),
        &sandbox.root.join("stderr.log"),
        &install.home,
        &mailbox,
    ] {
        ensure!(
            !is_visible(private, &readable)
                && !readable.iter().any(|root| root.starts_with(private)),
            "proof sandbox overlaps a private path: {}",
            private.display()
        );
    }
    ensure!(
        readable
            .iter()
            .all(|read| !read.starts_with(&work) && !work.starts_with(read)),
        "proof working directory overlaps a read-only mount"
    );
    access.insert(string(&work)?, "write");
    Ok(access)
}

#[cfg(not(target_os = "linux"))]
fn filesystem_access(
    _sandbox: &ProofSandbox,
    _install: &Installation,
    _cancel: &CancellationToken,
) -> Result<BTreeMap<String, &'static str>> {
    anyhow::bail!("RIFT Proof Agent requires Linux sandbox support")
}

fn tool_environment(sandbox: &ProofSandbox) -> Result<BTreeMap<String, String>> {
    let executable_dir = sandbox.lean.parent().context("Lean executable directory")?;
    let path = std::env::join_paths([executable_dir, Path::new("/usr/bin"), Path::new("/bin")])?;
    let imports = std::env::join_paths(&sandbox.lean_path)?;
    Ok(BTreeMap::from([
        ("PATH".into(), string(Path::new(&path))?),
        ("LEAN_PATH".into(), string(Path::new(&imports))?),
        ("TMPDIR".into(), string(&sandbox.work())?),
        ("RIFT_PROOF_SESSION".into(), "1".into()),
    ]))
}

fn read_candidate(work: &Path, task_name: &str) -> Result<Option<Vec<u8>>> {
    read_submission(work, task_name, "Candidate.lean", MAX_CANDIDATE_BYTES)
}

fn read_submission(
    work: &Path,
    task_name: &str,
    name: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    let directory_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let work = open(work, directory_flags, Mode::empty()).context("open proof workspace")?;
    let directory = openat(&work, task_name, directory_flags, Mode::empty())
        .context("open proof attempt directory")?;
    let opened = openat(
        &directory,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    );
    let file = match opened {
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        result => File::from(result.with_context(|| format!("open proof submission {name}"))?),
    };
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.nlink() == 1,
        "proof submission {name} must be a regular file with one link"
    );
    ensure!(
        metadata.len() <= limit as u64,
        "proof submission {name} exceeds the size limit"
    );
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= limit,
        "proof submission {name} exceeds the size limit"
    );
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires the pinned Codex CLI, a Lean binary, and Bubblewrap"]
    async fn real_codex_proof_sandbox_reads_adaptive_without_writing() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path().canonicalize()?;
        let adaptive = root.join("adaptive");
        let workspace = adaptive.join("workspace");
        let transcript = adaptive.join("transcript.jsonl");
        let proof = root.join("proof");
        let evidence = proof.join("evidence");
        fs::create_dir_all(&workspace)?;
        fs::create_dir_all(&evidence)?;
        fs::write(&transcript, b"Adaptive sandbox fixture\n")?;
        let sandbox = ProofSandbox {
            root: proof,
            adaptive_workspace: workspace,
            adaptive_transcript: transcript,
            evidence_root: evidence,
            lean: std::env::var_os("RIFT_TEST_PROOF_LEAN")
                .context("set RIFT_TEST_PROOF_LEAN to the pinned Lean executable")?
                .into(),
            lean_path: Vec::new(),
        };
        let work = sandbox.work();
        let lean = sandbox.lean.clone();
        let install = Installation::locate_in(root.join("codex")).await?;
        let resources = Resources::prepare(rift_core::SessionId(Uuid::new_v4()), 1);
        let mut agent = ProofAgent::start(
            &install,
            &resources,
            sandbox,
            None,
            "medium",
            1,
            &CancellationToken::new(),
        )
        .await?;
        fs::write(
            work.join("Tiny.lean"),
            b"import Lean\ntheorem checked : True := True.intro\n",
        )?;
        let conversation = agent.conversation.as_ref().context("proof conversation")?;
        let result = conversation
            .client
            .request(
                "command/exec",
                json!({
                    "command": [string(&lean)?, "-o", "Tiny.olean", "Tiny.lean"],
                    "cwd": work, "permissionProfile": PROFILE, "env": agent.environment,
                    "timeoutMs": 8000, "outputBytesCap": 2048,
                }),
            )
            .await?;
        ensure!(
            result["exitCode"] == 0 && work.join("Tiny.olean").is_file(),
            "Lean verification feedback cannot compile inside the Proof sandbox: {result}"
        );
        agent.stop().await;
        Ok(())
    }

    #[test]
    fn candidate_snapshot_refuses_links_and_oversized_files() -> Result<()> {
        let work = tempfile::tempdir()?;
        let task = Uuid::new_v4().to_string();
        let directory = work.path().join(&task);
        fs::create_dir(&directory)?;
        assert!(read_candidate(work.path(), &task)?.is_none());
        let external = work.path().join("external.lean");
        fs::write(&external, b"-- verified\nby trivial\n")?;
        let candidate = directory.join("Candidate.lean");
        symlink(&external, &candidate)?;
        assert!(read_candidate(work.path(), &task).is_err());
        fs::remove_file(&candidate)?;
        fs::hard_link(&external, &candidate)?;
        assert!(read_candidate(work.path(), &task).is_err());
        fs::remove_file(&candidate)?;
        fs::write(&candidate, vec![b'x'; MAX_CANDIDATE_BYTES + 1])?;
        assert!(read_candidate(work.path(), &task).is_err());
        fs::write(&candidate, b"-- verified\nby trivial\n")?;
        assert_eq!(
            read_candidate(work.path(), &task)?.as_deref(),
            Some(&b"-- verified\nby trivial\n"[..])
        );
        Ok(())
    }
}
