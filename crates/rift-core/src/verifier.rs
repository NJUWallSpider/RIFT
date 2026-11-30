use crate::{
    ArtifactId, ModelId,
    arithmetic::{Approximation, approximate_dot, exact_dot},
    bounds::Finite,
    model::{Model, VariableKind},
    solution::{Solution, SolutionError},
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tolerances {
    pub bound_feasibility: f64,
    pub row_feasibility: f64,
    pub integrality: f64,
    pub objective_abs: f64,
    pub objective_rel: f64,
}

impl Default for Tolerances {
    fn default() -> Self {
        Self {
            bound_feasibility: 1e-6,
            row_feasibility: 1e-6,
            integrality: 1e-6,
            objective_abs: 1e-7,
            objective_rel: 1e-14,
        }
    }
}

impl Tolerances {
    pub fn valid(self) -> bool {
        [
            self.bound_feasibility,
            self.row_feasibility,
            self.integrality,
            self.objective_abs,
            self.objective_rel,
        ]
        .into_iter()
        .all(|value| value.is_finite() && value >= 0.0)
            && self.integrality < 0.5
            && self.objective_rel < 1.0
    }

    pub fn objective_margin(self, a: f64, b: f64) -> f64 {
        self.objective_abs
            .max(self.objective_rel * a.abs().max(b.abs()))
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
    /// The canonical checked vector, after integer rounding when necessary.
    pub artifact_id: ArtifactId,
    #[serde(flatten)]
    pub quality: SolutionQuality,
}

#[derive(Debug)]
pub struct CheckedSolution {
    pub values: Vec<f64>,
    pub model_id: ModelId,
    pub quality: SolutionQuality,
}

impl CheckedSolution {
    pub fn verified(&self, artifact_id: ArtifactId) -> VerifiedSolution {
        VerifiedSolution {
            model_id: self.model_id,
            artifact_id,
            quality: self.quality,
        }
    }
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
    #[error("{error}")]
    Solution { error: SolutionError },
    #[error("invalid solution data: {message}")]
    Decode { message: String },
    #[error("non-finite value for variable {variable:?}")]
    NonFinite { variable: Box<str> },
    #[error("variable {variable:?} exceeds its bounds by {violation}")]
    BoundViolation {
        variable: Box<str>,
        value: f64,
        lower_bound: Option<f64>,
        upper_bound: Option<f64>,
        violation: f64,
    },
    #[error("variable {variable:?} differs from the nearest integer by {violation}")]
    IntegralityViolation {
        variable: Box<str>,
        value: f64,
        violation: f64,
    },
    #[error("row {row:?} exceeds its bounds by {violation}")]
    RowViolation {
        row: Box<str>,
        activity: f64,
        lower_bound: Option<f64>,
        upper_bound: Option<f64>,
        violation: f64,
    },
    #[error("unrepresentable numeric result for {location}")]
    NumericOverflow { location: String },
    #[error("invalid verification tolerances")]
    InvalidTolerances,
    #[error("verification interrupted")]
    Interrupted,
}

pub fn verify(
    model: &Model,
    solution: Solution,
    tolerances: Tolerances,
) -> Result<CheckedSolution, VerificationError> {
    verify_until(model, solution, tolerances, || false)
}

pub fn verify_until(
    model: &Model,
    solution: Solution,
    tolerances: Tolerances,
    mut interrupted: impl FnMut() -> bool,
) -> Result<CheckedSolution, VerificationError> {
    if !tolerances.valid() {
        return Err(VerificationError::InvalidTolerances);
    }
    let mut values = solution
        .into_original_order(model)
        .map_err(|error| VerificationError::Solution { error })?;
    let mut max_bound: f64 = 0.0;
    let mut max_integer: f64 = 0.0;
    for (index, (column, value)) in model.columns.iter().zip(&mut values).enumerate() {
        if index.is_multiple_of(4096) && interrupted() {
            return Err(VerificationError::Interrupted);
        }
        if !value.is_finite() {
            return Err(VerificationError::NonFinite {
                variable: column.name.clone(),
            });
        }
        if column.kind == VariableKind::Integer {
            let nearest = value.round();
            let violation = (*value - nearest).abs();
            if violation > tolerances.integrality {
                return Err(VerificationError::IntegralityViolation {
                    variable: column.name.clone(),
                    value: *value,
                    violation,
                });
            }
            max_integer = max_integer.max(violation);
            *value = nearest;
        }
        let violation = (column.lower - *value).max(*value - column.upper).max(0.0);
        if !violation.is_finite() {
            return Err(VerificationError::NumericOverflow {
                location: format!("variable {:?}", column.name),
            });
        }
        if violation > tolerances.bound_feasibility {
            return Err(VerificationError::BoundViolation {
                variable: column.name.clone(),
                value: *value,
                lower_bound: finite_option(column.lower),
                upper_bound: finite_option(column.upper),
                violation,
            });
        }
        max_bound = max_bound.max(violation);
    }
    let mut max_row: f64 = 0.0;
    for (i, row) in model.rows.iter().enumerate() {
        if i.is_multiple_of(256) && interrupted() {
            return Err(VerificationError::Interrupted);
        }
        let terms = model
            .matrix
            .row(i)
            .map(|(col, coefficient)| (coefficient, values[col]));
        let (activity, violation, failed) =
            check_row(terms, row.lower, row.upper, tolerances.row_feasibility);
        if !activity.is_finite() || !violation.is_finite() {
            return Err(VerificationError::NumericOverflow {
                location: format!("row {:?}", row.name),
            });
        }
        if failed {
            return Err(VerificationError::RowViolation {
                row: row.name.clone(),
                activity,
                lower_bound: finite_option(row.lower),
                upper_bound: finite_option(row.upper),
                violation,
            });
        }
        max_row = max_row.max(violation);
    }
    if interrupted() {
        return Err(VerificationError::Interrupted);
    }
    let objective_terms = std::iter::once((model.objective_offset, 1.0))
        .chain(model.objective.iter().copied().zip(values.iter().copied()));
    let objective = match approximate_dot(objective_terms.clone()) {
        Some(estimate)
            if estimate.error <= tolerances.objective_margin(estimate.value, estimate.value) =>
        {
            estimate.value
        }
        _ => exact_dot(objective_terms).as_f64(),
    };
    let objective =
        Finite::try_from(objective).map_err(|_| VerificationError::NumericOverflow {
            location: "objective".into(),
        })?;
    Ok(CheckedSolution {
        model_id: model.id,
        values,
        quality: SolutionQuality {
            objective,
            max_bound_violation: Finite::try_from(max_bound).expect("checked violations"),
            max_row_violation: Finite::try_from(max_row).expect("checked violations"),
            max_integrality_violation: Finite::try_from(max_integer).expect("checked violations"),
        },
    })
}

fn finite_option(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

fn check_row(
    terms: impl Iterator<Item = (f64, f64)> + Clone,
    lower: f64,
    upper: f64,
    tolerance: f64,
) -> (f64, f64, bool) {
    let bounds = [(lower, false), (upper, true)];
    if let Some(estimate) = approximate_dot(terms.clone())
        && bounds
            .iter()
            .all(|&(bound, side)| unambiguous(&estimate, bound, side, tolerance))
    {
        let value = estimate.value;
        let violation = (lower - value).max(value - upper).max(0.0);
        return (value, violation, violation > tolerance);
    }
    let exact = exact_dot(terms);
    let mut violation: f64 = 0.0;
    let mut failed = false;
    for (bound, upper) in bounds.into_iter().filter(|(bound, _)| bound.is_finite()) {
        let distance = exact.violation(bound, upper);
        violation = violation.max(distance.as_f64());
        failed |= distance.exceeds(tolerance);
    }
    (exact.as_f64(), violation, failed)
}

fn unambiguous(estimate: &Approximation, bound: f64, upper: bool, tolerance: f64) -> bool {
    if !bound.is_finite() {
        return true;
    }
    let delta = if upper {
        estimate.value - bound
    } else {
        bound - estimate.value
    };
    let comparison_error =
        4.0 * f64::EPSILON * estimate.value.abs().max(bound.abs()).max(tolerance);
    delta.is_finite() && (delta - tolerance).abs() > estimate.error + comparison_error
}
