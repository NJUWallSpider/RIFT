//! Identify the proof input by its bound declarations or its supplied object.
use super::*;
use rift_core::{ModelId, SessionId, event::ModelBinding};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Receipt {
    session_id: SessionId,
    original_mps_hash: ModelId,
    library_manifest_hash: String,
    revision: u64,
    snapshot: ArtifactId,
    module: String,
    declaration_name: String,
    verdict: String,
    dependencies: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Identity {
    base_module: String,
}

// Replay generates this file in a host-only directory after checking the
// declarations. No path, digest or dependency list comes from the client.
pub(super) async fn model_hash(root: &Path, line: &str, modules: &[String]) -> Result<ArtifactId> {
    let Identity { base_module } = serde_json::from_str(line).context("missing baseModel owner")?;
    ensure!(
        modules.contains(&base_module),
        "unexpected baseModel module {base_module}"
    );
    if crate::design::fixed_base() {
        // The proof must import the literal host module. No comparison to
        // the MPS and no model export are involved.
        ensure!(
            base_module == "BaseModel",
            "expected the fixed BaseModel module"
        );
        let root = root.to_owned();
        return tokio::task::spawn_blocking(move || crate::fixed::object_id(&root)).await?;
    }
    let path = root.join(".base-model");
    tokio::task::spawn_blocking(move || {
        ensure!(
            path.symlink_metadata()?.is_file(),
            "missing baseModel declarations"
        );
        let mut hash = blake3::Hasher::new();
        hash.update(b"RIFT.baseModel.v1\0")
            .update(base_module.as_bytes())
            .update(&[0]);
        ensure!(
            std::io::copy(&mut fs::File::open(&path)?, &mut hash)? > 0,
            "empty baseModel declarations"
        );
        // The rebuilt modules already preserve the model data.
        fs::remove_file(path)?;
        Ok(ArtifactId(hash.finalize()))
    })
    .await?
}

impl Replay {
    pub(crate) async fn binding_identity(
        &self,
        bindings: &Path,
        binding: &ModelBinding,
        model_id: ModelId,
        resources: &Resources,
    ) -> Result<ArtifactId> {
        // Use only the host rebuild consumed by the exact MPS comparison.
        let dir = bindings.join(binding.revision.to_string());
        let receipt: Receipt =
            serde_json::from_slice(&tokio::fs::read(dir.join("receipt.json")).await?)?;
        ensure!(
            receipt.verdict == "passed"
                && receipt.session_id == self.solvers.session
                && receipt.original_mps_hash == model_id
                && receipt.library_manifest_hash == self.solvers.library_hash
                && receipt.revision == binding.revision
                && receipt.snapshot == binding.snapshot
                && receipt.module == binding.module
                && receipt.declaration_name == binding.declaration
                && receipt.declaration_name == "baseModel"
                && receipt.dependencies.contains_key(&binding.module),
            "binding receipt differs from the current model submission"
        );
        let modules: Vec<_> = receipt.dependencies.into_keys().collect();
        ensure!(
            modules.iter().all(|m| crate::report::valid_name(m)),
            "invalid binding module"
        );
        let built = dir.join("built");
        let request = serde_json::json!({
            "goal": "", "binding": binding.module, "directory": built, "modules": modules
        });
        let line = tokio::time::timeout(Duration::from_secs(180), self.kernel(request, resources))
            .await
            .context("binding kernel check timed out")??;
        let result: ReplayOutcome = serde_json::from_str(&line)?;
        if let Some(error) = result.error {
            anyhow::bail!("binding kernel check: {error}");
        }
        ensure!(
            result.declarations > 0 && result.dependencies == modules,
            "incomplete binding check"
        );
        model_hash(&built, &line, std::slice::from_ref(&binding.module)).await
    }
}
