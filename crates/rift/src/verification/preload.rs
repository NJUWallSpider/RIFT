//! Lean header snapshots for scratch files only. Build once from the installed
//! libraries, never from an agent file or in VERIFT's verification state.
use super::{Engine, digest};
use crate::runtime::process::capture;
use anyhow::{Result, ensure};
use serde_json::json;
use std::{env, fs, path::PathBuf, time::Duration};

impl Engine {
    pub(crate) fn author_libraries(&self) -> Result<Vec<PathBuf>> {
        let mut paths = vec![self.home.join("author-lean").canonicalize()?];
        for entry in fs::read_dir(self.home.join("packages"))? {
            let lib = entry?.path().join(".lake/build/lib/lean");
            if lib.is_dir() {
                paths.push(lib.canonicalize()?);
            }
        }
        paths[1..].sort();
        Ok(paths)
    }

    pub(crate) fn scratch_setup(&self) -> String {
        let math = if self.has_mathlib_root() {
            "Mathlib"
        } else {
            "Mathlib.Data.Rat.Cast.Order"
        };
        let imports = [math, "Verift", "Verift.CP"].map(
            |module| json!({"module":module, "importAll":false, "isExported":true, "isMeta":false}),
        );
        json!({"name":"RiftScratch", "isModule":false, "imports":imports,
               "importArts":{}, "dynlibs":[], "plugins":[], "options":{}})
        .to_string()
    }

    // Lean persists absolute paths to its dependencies. Don't use a snapshot
    // after a move, a toolchain change or a change of default imports.
    pub(crate) fn scratch_snapshot(&self) -> Result<PathBuf> {
        let key = serde_json::to_vec(&(
            self.scratch_setup(),
            self.author_libraries()?,
            self.home.join("lean").canonicalize()?,
            &self.doctor["kernel"]["toolchain_id"],
            &self.doctor["rift"]["sources"],
        ))?;
        Ok(self
            .home
            .join("author-lean")
            .join(format!("imports-{}", &digest(&key)[..16])))
    }

    pub(crate) fn has_snapshot(&self) -> bool {
        self.scratch_snapshot()
            .is_ok_and(|dir| dir.join("header").is_file() && dir.join("header.deps").is_file())
    }

    pub(super) async fn preload(&self) -> Result<()> {
        if self.has_snapshot() {
            return Ok(());
        }
        println!(
            "Preloading Lean imports for Proof (once per installation, may take a few minutes) …"
        );
        let dir = tempfile::tempdir_in(&self.home)?;
        let setup = dir.path().join("setup.json");
        fs::write(&setup, self.scratch_setup())?;
        let lean = self.home.join("lean/bin/lean").canonicalize()?;
        let mut cmd = self.command(&lean, dir.path())?;
        cmd.env("LEAN_PATH", env::join_paths(self.author_libraries()?)?)
            .args(["--setup=setup.json", "--incr-header-save=header", "--stdin"]);
        let (status, out, err) = capture(cmd, Duration::from_secs(360)).await?;
        ensure!(
            status.success(),
            "Lean preload failed ({status}) {out} {err}"
        );
        let dest = self.scratch_snapshot()?;
        if let Err(e) = fs::rename(dir.path(), dest)
            && !self.has_snapshot()
        {
            return Err(e.into());
        }
        Ok(())
    }
}
