use super::{VerificationError, process};
use crate::{ModelId, SCHEMA_VERSION, bounds::ObjectiveSense};
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Command};

#[derive(Debug, Deserialize, Serialize)]
pub struct ModelMetadata {
    pub name: Box<str>,
    pub objective_sense: ObjectiveSense,
    pub objective_offset: f64,
    pub num_rows: usize,
    pub num_columns: usize,
    pub num_nonzeros: usize,
    pub column_order: Vec<Box<str>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sol_aliases: Vec<(usize, Box<str>)>,
}

impl ModelMetadata {
    pub fn with_identity(&self, model_id: ModelId) -> impl Serialize + '_ {
        #[derive(Serialize)]
        struct Metadata<'a> {
            schema_version: u32,
            model_hash: ModelId,
            #[serde(flatten)]
            original: &'a ModelMetadata,
        }

        Metadata {
            schema_version: SCHEMA_VERSION,
            model_hash: model_id,
            original: self,
        }
    }
}

/// Original variable order and coefficients exported by the MIPLIB reader for native solvers.
#[derive(Debug, Deserialize)]
pub struct Model {
    pub sense: ObjectiveSense,
    pub objective_offset: f64,
    pub objective: Vec<f64>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    pub matrix: CsrMatrix,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Column {
    pub name: Box<str>,
    pub sol_name: Option<Box<str>>,
    #[serde(deserialize_with = "lower_bound")]
    pub lower: f64,
    #[serde(deserialize_with = "upper_bound")]
    pub upper: f64,
    pub kind: VariableKind,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Row {
    pub name: Box<str>,
    #[serde(deserialize_with = "lower_bound")]
    pub lower: f64,
    #[serde(deserialize_with = "upper_bound")]
    pub upper: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VariableKind {
    Continuous,
    Integer,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct CsrMatrix<T = f64> {
    pub offsets: Vec<usize>,
    pub indices: Vec<usize>,
    pub values: Vec<T>,
}

impl CsrMatrix {
    pub fn row(&self, index: usize) -> impl Iterator<Item = (usize, f64)> + Clone + '_ {
        let range = self.offsets[index]..self.offsets[index + 1];
        self.indices[range.clone()]
            .iter()
            .copied()
            .zip(self.values[range].iter().copied())
    }
}

/// Linear MPS model exported directly from the checker's GMP rationals.
/// Scalars are base-10 integers or reduced `numerator/denominator` strings.
/// Absent lower and upper bounds represent negative and positive infinity, respectively.
#[derive(Debug, Deserialize, Serialize)]
pub struct ExactModel {
    pub sense: ObjectiveSense,
    pub objective_offset: Box<str>,
    pub objective: Vec<Box<str>>,
    pub columns: Vec<ExactColumn>,
    pub rows: Vec<ExactRow>,
    pub matrix: CsrMatrix<Box<str>>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ExactColumn {
    pub name: Box<str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sol_name: Option<Box<str>>,
    pub lower: Option<Box<str>>,
    pub upper: Option<Box<str>>,
    pub kind: VariableKind,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ExactRow {
    pub name: Box<str>,
    pub lower: Option<Box<str>>,
    pub upper: Option<Box<str>>,
}

fn lower_bound<'de, D: serde::Deserializer<'de>>(input: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(input)?.unwrap_or(f64::NEG_INFINITY))
}

fn upper_bound<'de, D: serde::Deserializer<'de>>(input: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(input)?.unwrap_or(f64::INFINITY))
}

pub fn read_model(
    model: &Path,
    mut interrupted: impl FnMut() -> bool,
) -> Result<Model, VerificationError> {
    let stdout = process::invoke(
        Command::new(process::executable()?)
            .arg("--model")
            .arg(model),
        &mut interrupted,
    )?;
    let model = process::read_json(stdout)?;
    if interrupted() {
        return Err(VerificationError::Interrupted);
    }
    Ok(model)
}

pub fn read_exact_model(
    model: &Path,
    interrupted: impl FnMut() -> bool,
) -> Result<ExactModel, VerificationError> {
    exact_model(&process::executable()?, model, interrupted)
}

pub(super) fn exact_model(
    checker: &Path,
    model: &Path,
    mut interrupted: impl FnMut() -> bool,
) -> Result<ExactModel, VerificationError> {
    let stdout = process::invoke(
        Command::new(checker).arg("--exact-model").arg(model),
        &mut interrupted,
    )?;
    let model = process::read_json(stdout)?;
    if interrupted() {
        return Err(VerificationError::Interrupted);
    }
    Ok(model)
}
