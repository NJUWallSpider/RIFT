//! Lean header snapshots for scratch files only. Build once from the installed
//! libraries, never from an agent file or in VERIFT's verification state.
use super::{Engine, digest};
use crate::runtime::process::capture;
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    time::Duration,
};

// The v3 plan emits these imports, plus the optional scheduling and native
// modules. Do not make the full Mathlib umbrella visible to scratch files.
const COMMON: [&str; 5] = [
    "Verift",
    "Verift.Claim",
    "Verift.View",
    "Verift.Fact",
    "Verift.Bounds",
];

#[derive(Clone, Copy)]
struct Profile {
    name: &'static str,
    scheduling: bool,
    native: bool,
}

const PROFILES: [Profile; 4] = [
    Profile {
        name: "base",
        scheduling: false,
        native: false,
    },
    Profile {
        name: "native",
        scheduling: false,
        native: true,
    },
    Profile {
        name: "cp",
        scheduling: true,
        native: false,
    },
    Profile {
        name: "cp-native",
        scheduling: true,
        native: true,
    },
];

impl Profile {
    fn modules(self) -> impl Iterator<Item = &'static str> {
        self.scheduling
            .then_some("Verift.Scheduling")
            .into_iter()
            .chain(COMMON)
            .chain(self.native.then_some("Verift.Native"))
    }

    fn setup(self) -> String {
        let imports: Vec<_> = self.modules().map(
            |module| json!({"module":module, "importAll":false, "isExported":true, "isMeta":false}),
        ).collect();
        json!({"name":"RiftScratch", "isModule":false, "imports":imports,
               "importArts":{}, "dynlibs":[], "plugins":[], "options":{}})
        .to_string()
    }
}

fn profile_for(header: &str) -> Option<Profile> {
    let imports = header
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_while(|s| s.strip_prefix("import "))
        .filter(|s| !matches!(*s, "Generated.Computation" | "Generated.Parameters"));
    PROFILES
        .into_iter()
        .find(|p| p.modules().eq(imports.clone()))
}

/// Runs only in the author-side client during prepare. Select a known
/// read-only profile, never pass agent-supplied imports to a host compiler.
pub(crate) fn select_scratch_profile(case: &Path) -> Result<()> {
    let Some(marker) = env::var_os("RIFT_LEAN_PROFILE") else {
        return Ok(());
    };
    let marker = Path::new(&marker);
    let (Some(job), Some(state)) = (case.parent(), marker.parent()) else {
        return Ok(());
    };
    let mut buf = Vec::new();
    fs::File::open(job.join("Generated/Spec.lean"))?
        .take(1024)
        .read_to_end(&mut buf)?;
    let profile = profile_for(&String::from_utf8_lossy(&buf)).unwrap_or(PROFILES[0]);
    let mut file = tempfile::NamedTempFile::new_in(state)?;
    writeln!(file, "{}", profile.name)?;
    file.persist(marker)?;
    Ok(())
}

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

    pub(crate) fn write_scratch_profiles(&self, dir: &Path) -> Result<()> {
        fs::create_dir(dir)?;
        for profile in PROFILES {
            fs::write(dir.join(format!("{}.json", profile.name)), profile.setup())?;
            let snapshot = self.scratch_snapshot(profile)?;
            if snapshot.is_dir() {
                symlink(snapshot, dir.join(profile.name))?;
            }
        }
        Ok(())
    }

    // Lean persists absolute paths to its dependencies. Don't use a snapshot
    // after a move, a toolchain change or a change of default imports.
    fn scratch_snapshot(&self, profile: Profile) -> Result<PathBuf> {
        let key = serde_json::to_vec(&(
            profile.setup(),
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
        PROFILES.into_iter().all(|p| self.ready(p))
    }

    fn ready(&self, profile: Profile) -> bool {
        self.scratch_snapshot(profile)
            .is_ok_and(|dir| dir.join("header").is_file() && dir.join("header.deps").is_file())
    }

    pub(super) async fn preload(&self) -> Result<()> {
        if self.has_snapshot() {
            return Ok(());
        }
        println!(
            "Preloading Lean imports for Proof (once per installation, may take a few minutes) …"
        );
        for profile in PROFILES {
            if !self.ready(profile) {
                self.preload_profile(profile).await?;
            }
        }
        Ok(())
    }

    async fn preload_profile(&self, profile: Profile) -> Result<()> {
        let dir = tempfile::tempdir_in(&self.home)?;
        fs::write(dir.path().join("setup.json"), profile.setup())?;
        let lean = self.home.join("lean/bin/lean").canonicalize()?;
        let mut cmd = self.command(&lean, dir.path())?;
        cmd.env("LEAN_PATH", env::join_paths(self.author_libraries()?)?)
            .args(["--setup=setup.json", "--incr-header-save=header", "--stdin"]);
        let (status, out, err) = capture(cmd, Duration::from_secs(360)).await?;
        ensure!(
            status.success(),
            "Lean preload failed ({status}) {out} {err}"
        );
        let dest = self.scratch_snapshot(profile)?;
        if let Err(e) = fs::rename(dir.path(), dest)
            && !self.ready(profile)
        {
            return Err(e.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_uses_only_the_imports_of_a_recognized_plan() {
        let base = "import Verift\nimport Verift.Claim\nimport Verift.View\nimport Verift.Fact\nimport Verift.Bounds\n\n";
        for (cp, native, expected) in [
            ("", "", "base"),
            ("", "import Verift.Native\n", "native"),
            ("import Verift.Scheduling\n", "", "cp"),
            (
                "import Verift.Scheduling\n",
                "import Verift.Native\n",
                "cp-native",
            ),
        ] {
            let header = format!("{cp}{base}{native}namespace Generated.Spec\n");
            let profile = profile_for(&header).unwrap();
            assert_eq!(profile.name, expected);
            let generated = format!("import Generated.Parameters\n{header}");
            assert_eq!(profile_for(&generated).unwrap().name, expected);
            let setup: serde_json::Value = serde_json::from_str(&profile.setup()).unwrap();
            let imports = setup["imports"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["module"].as_str().unwrap());
            assert!(imports.eq(header.lines().filter_map(|l| l.strip_prefix("import "))));
        }
        assert!(profile_for(&format!("{base}import Mathlib\n")).is_none());
    }
}
