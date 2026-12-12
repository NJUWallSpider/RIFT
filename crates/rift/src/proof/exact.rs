use anyhow::{Result, ensure};
use rift_core::{
    bounds::{Finite, ObjectiveSense},
    miplib::{ExactModel, VariableKind},
};
use std::fmt::Write as _;

pub(super) const CLAIM_ROOTS: &str = "\ndef Verified : Prop := model.ValidLowerBound bound\n\
    \ndef Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)\n\
    \nend Rift.Target\n";

/// Generates the protected Lean statement from the original exact MPS export.
/// Names stay in the JSON export; only numeric data and positional indices enter Lean.
pub(super) fn lean_target(model: &ExactModel, bound: Finite) -> Result<String> {
    check_dimensions(model)?;
    let matrix = &model.matrix;
    let mut target = String::from(
        "import RIFTProof.Model\n\nnamespace Rift.Target\n\ndef model : Mip where\n  columns := [",
    );
    let mut comma = "";
    for column in &model.columns {
        let lower = lean_bound(column.lower.as_deref())?;
        let upper = lean_bound(column.upper.as_deref())?;
        let integer = column.kind == VariableKind::Integer;
        write!(
            target,
            "{comma}\n    {{ lower := {lower}, upper := {upper}, integer := {integer} }}"
        )?;
        comma = ",";
    }
    target.push_str("]\n  rows := [");
    comma = "";
    for (row, offsets) in model.rows.iter().zip(matrix.offsets.windows(2)) {
        let lower = lean_bound(row.lower.as_deref())?;
        let upper = lean_bound(row.upper.as_deref())?;
        write!(
            target,
            "{comma}\n    {{ lower := {lower}, upper := {upper}, entries := ["
        )?;
        let range = offsets[0]..offsets[1];
        lean_entries(
            &mut target,
            matrix.indices[range.clone()]
                .iter()
                .copied()
                .zip(matrix.values[range].iter().map(Box::as_ref)),
        )?;
        target.push_str("] }");
        comma = ",";
    }
    target.push_str("]\n  objective := [");
    lean_entries(
        &mut target,
        model.objective.iter().map(Box::as_ref).enumerate(),
    )?;

    let offset = lean_rational(&model.objective_offset)?;
    let sense = match model.sense {
        ObjectiveSense::Minimize => "minimize",
        ObjectiveSense::Maximize => "maximize",
    };
    let bound = lean_binary64(bound);
    writeln!(
        target,
        "]\n  offset := {offset}\n  sense := .{sense}\n\ndef bound : ℚ := {bound}"
    )?;
    target.push_str(CLAIM_ROOTS);
    Ok(target)
}

pub(super) fn check_dimensions(model: &ExactModel) -> Result<()> {
    let size = model.columns.len();
    let matrix = &model.matrix;
    ensure!(
        model.objective.len() == size
            && matrix.indices.len() == matrix.values.len()
            && matrix.offsets.len() == model.rows.len() + 1
            && matrix.offsets.first() == Some(&0)
            && matrix.offsets.last() == Some(&matrix.values.len())
            && matrix.offsets.is_sorted()
            && matrix.indices.iter().all(|index| *index < size),
        "inconsistent dimensions in exact MPS export"
    );
    Ok(())
}

pub(super) fn lean_entries<'a>(
    target: &mut String,
    entries: impl Iterator<Item = (usize, &'a str)>,
) -> Result<()> {
    let mut comma = "";
    for (index, value) in entries {
        let value = lean_rational(value)?;
        if value != "0" {
            write!(target, "{comma}\n      ({index}, {value})")?;
            comma = ",";
        }
    }
    Ok(())
}

pub(super) fn lean_bound(value: Option<&str>) -> Result<String> {
    match value {
        Some(value) => Ok(format!("some ({})", lean_rational(value)?)),
        None => Ok("none".into()),
    }
}

pub(super) fn lean_rational(value: &str) -> Result<String> {
    let (numerator, denominator) = value.split_once('/').unwrap_or((value, "1"));
    let digits = numerator.strip_prefix('-').unwrap_or(numerator);
    ensure!(
        !digits.is_empty()
            && digits.bytes().all(|ch| ch.is_ascii_digit())
            && denominator.as_bytes().first().is_some_and(|ch| *ch != b'0')
            && denominator.bytes().all(|ch| ch.is_ascii_digit()),
        "invalid rational in exact MPS export"
    );
    if denominator == "1" {
        Ok(numerator.into())
    } else {
        Ok(format!("({numerator} / {denominator})"))
    }
}

/// The Controller's normalized binary64 claim denotes its exact dyadic value.
pub(super) fn lean_binary64(value: Finite) -> String {
    let value = value.get();
    if value == 0.0 {
        return "0".into();
    }
    let bits = value.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1_u64 << 52) - 1);
    let (mantissa, power) = if exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1_u64 << 52), exponent - 1023 - 52)
    };
    let cancel = (mantissa.trailing_zeros() as i32).min((-power).max(0));
    let mantissa = (mantissa >> cancel) as i64;
    let signed = if value.is_sign_negative() {
        -mantissa
    } else {
        mantissa
    };
    match power + cancel {
        0 => signed.to_string(),
        positive if positive > 0 => format!("({signed} * 2 ^ {positive})"),
        negative => format!("({signed} / 2 ^ {})", -negative),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_bound_preserves_binary64_value() {
        let lean = |value| lean_binary64(Finite::try_from(value).unwrap());
        assert_eq!(lean(-0.0), "0");
        assert_eq!(lean(-3.0), "-3");
        assert_eq!(lean(0.1), "(3602879701896397 / 2 ^ 55)");
        assert_eq!(lean(f64::from_bits(1)), "(1 / 2 ^ 1074)");
        assert_eq!(lean(f64::MAX), "(9007199254740991 * 2 ^ 971)");
    }

    #[test]
    fn rational_literals_admit_only_checker_number_syntax() {
        assert_eq!(lean_rational("-3/10").unwrap(), "(-3 / 10)");
        for value in ["1/0", "2/-1", "1/1/1", "", "1e10", "1\naxiom injected"] {
            assert!(lean_rational(value).is_err(), "{value}");
        }
    }
}
