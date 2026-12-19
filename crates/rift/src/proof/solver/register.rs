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
    for field in ["RIFT.Model.v1", library, backend, declarations, application] {
        hash.update(field.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

impl Replay {
    pub(super) async fn register(
        &self,
        job: &Job,
        home: &Path,
        resources: &Resources,
    ) -> Result<Binding> {
        let started = Instant::now();
        let archive = job.snapshot.clone();
        let dir = home.to_owned();
        let modules =
            tokio::task::spawn_blocking(move || archive::unpack(&archive, &dir)).await??;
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
        let request = json!({"goal":"", "modules":modules, "directory":home, "model":job.term,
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
            serde_json::from_slice(&fs::read(home.join(".roots"))?)?;
        let cached = known.get(&declaration_roots);
        let declarations_hash = match cached {
            Some(hash) => hash.clone(),
            None => sha(&home.join(".deps-0"))?,
        };
        let application_hash = sha(&home.join(".model-0"))?;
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
        let mut cmd = Command::new(&self.solvers.python);
        cmd.current_dir(home)
            .env_clear()
            .env("RIFT_LEAN_PREFIX", &self.prefix)
            .env("LEAN_NUM_THREADS", job.options["threads"].to_string())
            .env("LEAN_PATH", &self.imports)
            .args(["-I", "-B"])
            .arg(self.root.join("bind.py"))
            .arg("--solve")
            .arg(&job.backend)
            .args(&modules);
        let (status, out, err) = capture_with(cmd, Duration::from_secs(360), |cmd| {
            resources.spawn(cmd, Role::Adaptive)
        })
        .await?;
        ensure!(status.success(), "model export failed: {out}{err}");
        let binding = Binding {
            model_key: key,
            library_hash,
            declarations_hash,
            application_hash,
            snapshot_hash,
            declaration_roots,
            reused_declarations: cached.is_some(),
            registration_ms,
            expansion_ms: elapsed(start),
        };
        let mut entry = serde_json::to_vec(&json!({"requestId": job.id, "backend": job.backend,
            "sessionId": self.solvers.session, "binding": binding}))?;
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
