#![cfg(feature = "test-fixtures")]

use rift_core::{
    result::SolveResult,
    state::{LaneStatus, TerminationReason},
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

#[path = "runtime/export.rs"]
mod export;
#[path = "runtime/history.rs"]
mod history;
#[path = "runtime/language.rs"]
mod language;
#[path = "runtime/preflight.rs"]
mod preflight;
#[path = "runtime/solo.rs"]
mod solo;

#[path = "runtime/startup.rs"]
mod startup;

#[path = "runtime/storage.rs"]
mod storage;

#[path = "runtime/lanes.rs"]
mod lanes;

#[path = "runtime/proof.rs"]
mod proof;

#[path = "runtime/observer.rs"]
mod observer;

const MPS: &str =
    "NAME Test\nROWS\n N objective\n G row\nCOLUMNS\n x objective 1 row 1\nRHS\n r row 4\nENDATA\n";

struct Fixture {
    temp: TempDir,
    model: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("input model.mps");
        fs::write(&model, MPS).unwrap();
        symlink(
            env!("CARGO_BIN_EXE_rift-test-worker"),
            temp.path().join("rift-worker-highs"),
        )
        .unwrap();
        Self { temp, model }
    }

    fn with_lean() -> Self {
        let f = Self::new();
        let packages = PathBuf::from(std::env::var_os("RIFT_MATHLIB_PACKAGES").unwrap());
        let project = packages.parent().unwrap().parent().unwrap();
        fs::create_dir(f.temp.path().join("lean")).unwrap();
        symlink(project, f.temp.path().join("lean/4.36.0")).unwrap();
        f
    }

    fn rift(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rift"));
        // Keep native SDK overrides out of the deliberately unversioned
        // worker fixture. The native integration suite exercises real SDKs.
        for backend in ["highs", "scip", "gurobi", "copt"] {
            command.env_remove(rift_core::dependencies::library_override(backend));
        }
        command
            .env("LC_ALL", "C")
            .env("RIFT_WORKER_DIR", self.temp.path())
            .env("RIFT_CODEX_PATH", env!("CARGO_BIN_EXE_rift-test-codex"))
            .env("RIFT_TEST_FIXTURES", "1")
            .env_remove("RIFT_LEAN_PREFIX")
            .env("RIFT_DATA_DIR", self.temp.path())
            .env("RIFT_CONFIG_FILE", self.temp.path().join("config.toml"));
        command
    }

    fn solve(&self, scenario: &str, limit: f64, explicit: bool, format: &str) -> Command {
        let mut command = self.rift();
        if explicit {
            command.arg("solve");
        }
        if matches!(scenario, "" | "infeasible") {
            command.env("RIFT_TEST_CODEX_SCENARIO", "await_stop");
        }
        command
            .arg(&self.model)
            .args([
                "--no-observer",
                "--no-tui",
                "--format",
                format,
                "--time-limit",
            ])
            .arg(limit.to_string())
            .env("RIFT_TEST_SCENARIO", scenario);
        command
    }

    fn root(&self) -> PathBuf {
        fs::read_dir(self.temp.path().join("runs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    }
}

fn checked(output: Output, exit_code: i32) -> SolveResult {
    assert_eq!(
        output.status.code(),
        Some(exit_code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: SolveResult = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&output.stdout)));
    result.validate_evidence(None).unwrap();
    result
}
