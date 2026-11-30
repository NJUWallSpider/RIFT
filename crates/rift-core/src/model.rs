use crate::{ModelId, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};

/// Original variable order and coefficient values from the frozen MPS input.
#[derive(Debug)]
pub struct Model {
    pub id: ModelId,
    pub name: Box<str>,
    pub sense: ObjectiveSense,
    pub objective_offset: f64,
    pub objective: Vec<f64>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    pub matrix: CsrMatrix,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: Box<str>,
    pub lower: f64,
    pub upper: f64,
    pub kind: VariableKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: Box<str>,
    pub lower: f64,
    pub upper: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableKind {
    Continuous,
    Integer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveSense {
    #[default]
    Minimize,
    Maximize,
}

impl ObjectiveSense {
    /// Converts between original objective units and the internal minimization units.
    pub fn normalize(self, value: f64) -> f64 {
        match self {
            Self::Minimize => value,
            Self::Maximize => -value,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CsrMatrix {
    pub offsets: Vec<usize>,
    pub indices: Vec<usize>,
    pub values: Vec<f64>,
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

#[derive(Debug, Serialize)]
pub struct ModelMetadata<'a> {
    pub schema_version: u32,
    pub model_hash: ModelId,
    pub name: &'a str,
    pub objective_sense: ObjectiveSense,
    pub objective_offset: f64,
    pub num_rows: usize,
    pub num_columns: usize,
    pub num_nonzeros: usize,
    pub column_order: Vec<&'a str>,
}

impl Model {
    pub fn metadata(&self) -> ModelMetadata<'_> {
        ModelMetadata {
            schema_version: SCHEMA_VERSION,
            model_hash: self.id,
            name: &self.name,
            objective_sense: self.sense,
            objective_offset: self.objective_offset,
            num_rows: self.rows.len(),
            num_columns: self.columns.len(),
            num_nonzeros: self.matrix.values.len(),
            column_order: self.columns.iter().map(|column| &*column.name).collect(),
        }
    }
}
