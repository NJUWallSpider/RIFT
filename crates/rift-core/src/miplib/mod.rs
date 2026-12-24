//! Model loading and solution checks through the MIPLIB Solution Checker.

mod model;
mod process;

use crate::{ArtifactId, ModelId, bounds::Finite};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::Command,
};
use thiserror::Error;

pub use model::{Column, CsrMatrix, Model, ModelMetadata, Row, VariableKind, read_model};
pub use process::version;

#[derive(Debug)]
pub struct SolutionChecker {
    executable: PathBuf,
    model: PathBuf,
}

impl SolutionChecker {
    pub fn new(model: &Path) -> Result<Self, VerificationError> {
        Ok(Self {
            executable: process::executable()?,
            model: std::path::absolute(model).map_err(checker_error)?,
        })
    }

    /// Exact JSON Lines records for model binding, using the same reader as SOL verification.
    pub fn exact_model(
        &self,
        interrupted: impl FnMut() -> bool,
    ) -> Result<File, VerificationError> {
        process::invoke(
            Command::new(&self.executable)
                .arg("--exact")
                .arg(&self.model),
            interrupted,
        )
    }

    /// Stream each constraint and its nonzero entries once, without combining
    /// repeated entries or splitting ranged rows. Used by direct Lean translation.
    pub fn sparse_model(
        &self,
        interrupted: impl FnMut() -> bool,
    ) -> Result<File, VerificationError> {
        process::invoke(
            Command::new(&self.executable)
                .arg("--sparse")
                .arg(&self.model),
            interrupted,
        )
    }

    pub fn inspect(
        &self,
        interrupted: impl FnMut() -> bool,
    ) -> Result<ModelMetadata, VerificationError> {
        process::read_json(process::invoke(
            Command::new(&self.executable)
                .arg("--metadata")
                .arg(&self.model),
            interrupted,
        )?)
    }

    pub fn check(
        &self,
        solution: &Path,
        interrupted: impl FnMut() -> bool,
    ) -> Result<CheckedSolution, VerificationError> {
        let metadata = solution.metadata().map_err(decode_error)?;
        if !metadata.is_file() {
            return Err(decode_error("SOL input must be a regular file"));
        }
        let quality = process::read_json(process::invoke(
            Command::new(&self.executable)
                .arg(&self.model)
                .arg(solution)
                .args(["1e-6", "1e-5"]),
            interrupted,
        )?)?;
        Ok(CheckedSolution {
            quality,
            source: solution.to_owned(),
        })
    }
}

pub struct CheckedSolution {
    pub quality: SolutionQuality,
    source: PathBuf,
}

impl CheckedSolution {
    pub fn write_sol(
        &self,
        mut writer: impl Write,
        mut interrupted: impl FnMut() -> bool,
    ) -> io::Result<()> {
        let mut input = BufReader::new(File::open(&self.source)?);
        let mut header = Vec::new();
        loop {
            if input.read_until(b'\n', &mut header)? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "missing =obj= header",
                ));
            }
            if header.iter().any(|byte| !whitespace(byte)) {
                break;
            }
            header.clear();
        }
        writeln!(writer, "=obj= {:e}", self.quality.objective.get())?;
        loop {
            if interrupted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "verification interrupted",
                ));
            }
            let bytes = input.fill_buf()?;
            if bytes.is_empty() {
                return Ok(());
            }
            writer.write_all(bytes)?;
            let used = bytes.len();
            input.consume(used);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolutionQuality {
    pub objective: Finite,
    pub max_bound_violation: Finite,
    pub max_row_violation: Finite,
    pub max_integrality_violation: Finite,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifiedSolution {
    pub model_id: ModelId,
    /// The content hash of the checked solution artifact.
    pub artifact_id: ArtifactId,
    #[serde(flatten)]
    pub quality: SolutionQuality,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum VerificationResult {
    Accepted { solution: VerifiedSolution },
    Rejected { error: VerificationError },
}

#[derive(Clone, Debug, Error, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum VerificationError {
    #[error("invalid MIPLIB SOL data: {message}")]
    Decode { message: String },
    #[error("MIPLIB Solution Checker rejected the candidate: {diagnostics}")]
    MiplibRejected { diagnostics: String },
    #[error("MIPLIB Solution Checker: {message}")]
    Checker { message: String },
    #[error("verification interrupted")]
    Interrupted,
}

fn whitespace(byte: &u8) -> bool {
    byte.is_ascii_whitespace() || *byte == b'\x0b'
}

fn checker_error(error: impl std::fmt::Display) -> VerificationError {
    VerificationError::Checker {
        message: error.to_string(),
    }
}

fn decode_error(error: impl std::fmt::Display) -> VerificationError {
    VerificationError::Decode {
        message: error.to_string(),
    }
}
