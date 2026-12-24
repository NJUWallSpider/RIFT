//! Registration is the only place that can expand a session model. The CLI
//! supplies a term and object files, never solver input, a binding or a key.
use super::*;
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Binding {
    pub model_key: String,
    pub library_hash: String,
    pub declarations_hash: String,
    pub application_hash: String,
    pub model_summary: String,
    pub snapshot_hash: String,
    pub declaration_roots: Vec<String>,
    pub reused_declarations: bool,
    pub registration_ms: u64,
    pub expansion_ms: u64,
}

pub(super) fn model_key(
    library: &str,
    backend: &str,
    declarations: &str,
    application: &str,
) -> String {
    let mut hash = Sha256::new();
    for field in ["RIFT.Model.v2", library, backend, declarations, application] {
        hash.update(field.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

// A checked-out worker belongs to exactly one immutable snapshot. Keep only
// one idle worker per session. Concurrent solves can export independently.
// Cancellation, a failed request or a different snapshot drops the sandbox.
pub(super) struct Exporter {
    server: Option<Server>,
    roots: Option<Vec<String>>,
    work: tempfile::TempDir,
    snapshot: PathBuf,
    modules: Vec<String>,
    started: Instant,
}

impl Exporter {
    async fn new(snapshot: PathBuf, root: &Path) -> Result<Self> {
        let work = tempfile::tempdir_in(root.parent().context("missing session root")?)?;
        let dir = work.path().to_owned();
        let archive = snapshot.clone();
        let modules =
            tokio::task::spawn_blocking(move || archive::unpack(&archive, &dir)).await??;
        fs::create_dir(work.path().join("exports"))?;
        Ok(Self {
            server: None,
            roots: None,
            work,
            snapshot,
            modules,
            started: Instant::now(),
        })
    }

    fn start(&mut self, replay: &Replay, resources: &Resources) -> Result<()> {
        if self.server.is_none() {
            let mut cmd = Command::new(&replay.solvers.python);
            cmd.current_dir(self.work.path())
                .env_clear()
                .env("RIFT_LEAN_PREFIX", &replay.prefix)
                .env("RIFT_EXPORT_BIN", &replay.exporter)
                .env("LEAN_NUM_THREADS", "1")
                .env("LEAN_PATH", &replay.imports)
                .args(["-I", "-B"])
                .arg(replay.root.join(crate::design::solver_export_script()))
                .arg("--serve")
                .args(&self.modules)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(replay.root.join("export.log"))?,
                );
            let mut process = resources.spawn(cmd, Role::Adaptive)?;
            let output = BufReader::new(process.child.stdout.take().context("exporter stdout")?);
            self.server = Some(Server { process, output });
        }
        Ok(())
    }

    async fn export(&mut self, backend: &str) -> Result<bool> {
        let server = self.server.as_mut().context("missing exporter")?;
        let input = server
            .process
            .child
            .stdin
            .as_mut()
            .context("exporter stdin")?;
        input.write_all(format!("{}\n", backend).as_bytes()).await?;
        input.flush().await?;
        let mut line = String::new();
        ensure!(
            server.output.read_line(&mut line).await? > 0,
            "model exporter exited, see export.log"
        );
        match line.trim() {
            "ok" => Ok(false),
            "reused" => Ok(true),
            message => anyhow::bail!("model export failed: {message}"),
        }
    }
}

impl Replay {
    pub(super) async fn register(
        &self,
        job: &Job,
        home: &Path,
        resources: &Resources,
    ) -> Result<Binding> {
        let started = Instant::now();
        // Archive paths are content-addressed by the host. Never carry a
        // resident environment across module changes. Retire it well before
        // the sandbox's cumulative CPU limit.
        let cached = self.solvers.exporter.lock().unwrap().take();
        let mut exporter = match cached
            .filter(|e| e.snapshot == job.snapshot && e.started.elapsed() < Duration::from_secs(90))
        {
            Some(w) => w,
            None => Exporter::new(job.snapshot.clone(), &self.root).await?,
        };
        // Only the trusted library is loaded until the first backend line,
        // which is sent after successful kernel registration.
        if self.solvers.threads > 1 {
            exporter.start(self, resources)?;
        }
        let dir = exporter.work.path();
        let modules = &exporter.modules;
        let snapshot_hash = job
            .snapshot
            .file_stem()
            .and_then(|s| s.to_str())
            .context("missing model snapshot")?
            .to_owned();
        // A solve loop normally imports identical objects for every instance.
        // Reuse only a previously sealed closure from that exact archive. The
        // kernel still checks every application and supplies its own roots.
        let known: BTreeMap<_, _> = self
            .solvers
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|r| &r.receipt.binding)
            .filter(|b| b.snapshot_hash == snapshot_hash)
            .map(|b| (b.declaration_roots.clone(), b.declarations_hash.clone()))
            .collect();
        let request = json!({"goal":"", "modules":modules, "directory":dir, "model":job.term,
            "cachedRoots": known.keys().collect::<Vec<_>>()});
        let line = tokio::time::timeout(Duration::from_secs(180), self.kernel(request, resources))
            .await??;
        let reply: Value = serde_json::from_str(&line)?;
        if let Some(error) = reply["error"].as_str() {
            anyhow::bail!("model registration: {error}");
        }
        ensure!(
            reply["model_groups"] == json!([0]) && reply["dependencies"] == json!(modules),
            "incomplete kernel registration"
        );
        let declaration_roots: Vec<String> =
            serde_json::from_slice(&fs::read(dir.join(".roots"))?)?;
        // The native library covers exactly one audited definition closure.
        // A new root needs its own process to avoid stale global symbols.
        let reused_exporter = exporter.roots.as_ref() == Some(&declaration_roots);
        if exporter.roots.is_some() && !reused_exporter {
            exporter.server = None;
        }
        exporter.roots = Some(declaration_roots.clone());
        let cached = known.get(&declaration_roots);
        let declarations_hash = match cached {
            Some(hash) => hash.clone(),
            None => sha(&dir.join(".deps-0"))?,
        };
        let application_hash = sha(&dir.join(".model-0"))?;
        let model_summary = reply["model_summaries"][0]
            .as_str()
            .context("missing checked model summary")?
            .to_owned();
        let library_hash = self.solvers.library_hash.clone();
        let key = model_key(
            &library_hash,
            &job.backend,
            &declarations_hash,
            &application_hash,
        );
        let registration_ms = elapsed(started);
        let start = Instant::now();
        fs::create_dir(home.join("exports"))?;
        exporter.start(self, resources)?;
        // CP-SAT uses a different stream (rift-cp). Compare the linear
        // expansion from the same frozen application before asking the
        // exporter for the native CP stream. No extra optimization is run.
        let check = crate::design::orchestration();
        let first = if check { "highs" } else { job.backend.as_str() };
        let mut reused_body =
            tokio::time::timeout(Duration::from_secs(360), exporter.export(first))
                .await
                .context("model export timed out")??;
        let input = exporter.work.path().join("exports/model.jsonl");
        ensure!(input.symlink_metadata()?.is_file(), "invalid model output");
        if check {
            let original = self
                .root
                .parent()
                .context("missing session root")?
                .join("bindings/original.jsonl");
            let expanded = input.clone();
            tokio::task::spawn_blocking(move || {
                crate::compare::match_files(&original, &expanded).map(|_| ())
            })
            .await??;
            if job.backend == "cpSat" {
                fs::remove_file(&input)?;
                reused_body =
                    tokio::time::timeout(Duration::from_secs(360), exporter.export("cpSat"))
                        .await
                        .context("CP model export timed out")??;
                ensure!(input.symlink_metadata()?.is_file(), "invalid CP output");
            }
        }
        let dir = exporter.work.path();
        fs::rename(input, home.join("exports/model.jsonl"))?;
        if cached.is_none() {
            fs::remove_file(dir.join(".deps-0"))?;
        }
        for f in [".model-0", ".roots", ".native"] {
            fs::remove_file(dir.join(f))?;
        }
        *self.solvers.exporter.lock().unwrap() = Some(exporter);
        let binding = Binding {
            model_key: key,
            library_hash,
            declarations_hash,
            application_hash,
            model_summary,
            snapshot_hash,
            declaration_roots,
            reused_declarations: cached.is_some(),
            registration_ms,
            expansion_ms: elapsed(start),
        };
        let mut entry = serde_json::to_vec(&json!({"requestId": job.id, "backend": job.backend,
            "sessionId": self.solvers.session, "binding": binding,
            "reusedExporter": reused_exporter, "reusedLinearBody": reused_body}))?;
        entry.push(b'\n');
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(
                self.root
                    .parent()
                    .context("session root")?
                    .join("model-expansions.jsonl"),
            )?
            .write_all(&entry)?;
        Ok(binding)
    }
}
