//! Read-only run history and the lifetime of staged inputs.
mod history;
mod record;
mod storage;
mod verify;

pub(crate) use history::read;
pub(crate) use storage::storage;
pub(crate) use verify::verify;

use crate::{
    agent::Environment,
    session::{self, SessionPaths},
};
use std::{fs, io, path::Path};

pub(crate) struct Staged {
    paths: SessionPaths,
    keep_input: bool,
}

impl Staged {
    pub(crate) fn new(paths: &SessionPaths, keep_input: bool) -> Self {
        Self {
            paths: paths.clone(),
            keep_input,
        }
    }

    pub(crate) fn finish(self, summary: &serde_json::Value) {
        // Column order and SOL aliases are only needed by the live agent.
        if !self.keep_input
            && let Err(err) =
                session::write_json(&self.paths.input.join("model.meta.json"), summary)
        {
            eprintln!("rift: could not compact model metadata: {err:#}");
        }
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // Early return (e.g. malformed MPS) also releases the run-local copy.
        // Never traverse the agent workspace or remove user-provided paths.
        if !self.keep_input {
            remove(&self.paths.model());
        }
        remove(&self.paths.bindings.join("original.jsonl"));
        remove(&self.paths.root.join("tools/bin/rift"));
        for module in Environment::staged_modules() {
            remove(&self.paths.root.join(module));
        }
    }
}

fn remove(path: &Path) {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        eprintln!(
            "rift: could not remove temporary file {}: {err}",
            path.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_preserves_evidence_and_agent_files() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let paths = SessionPaths::create(
            temp.path(),
            rift_core::SessionId(uuid::Uuid::new_v4()),
            true,
        )?;
        let disposable = [
            "input/model.mps.gz",
            "bindings/original.jsonl",
            "tools/bin/rift",
            "tools/lean/RIFT/Model.olean",
            "tools/lean/RIFT/Solver/HiGHS.ir",
        ];
        let evidence = [
            "bindings/1/receipt.json",
            "tools/solves/1/receipt.json",
            "tools/lean/RIFTGoal/G1.olean",
            "artifacts/solutions/best.sol",
            "artifacts/proofs/Proof.olean",
            "adaptive/workspace/model.mps.gz",
        ];
        for file in disposable.iter().chain(evidence.iter()) {
            let file = paths.root.join(file);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, "test")?;
        }
        Staged::new(&paths, false).finish(&serde_json::json!({"num_rows": 5}));
        for file in disposable {
            assert!(!paths.root.join(file).exists(), "{file}");
        }
        for file in evidence {
            assert_eq!(fs::read(paths.root.join(file))?, b"test");
        }
        Ok(())
    }
}
