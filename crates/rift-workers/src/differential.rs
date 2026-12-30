//! Run each installed SDK in a separate test process, as documented in CONTRIBUTING.md.
//! Loading two different bundled C++ runtimes in one process is order dependent.
use anyhow::{Context, Result};
use rift_core::miplib::{self, Model, VariableKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{CStr, CString},
    fs,
};

const FIXED_MPS: &str = include_str!("../tests/fixtures/native-shape.mps");

#[cfg(feature = "highs")]
#[test]
#[ignore = "requires the installed HiGHS SDK library"]
fn highs_mps() -> Result<()> {
    compare_reader(crate::highs::round_trip_mps)
}

#[cfg(feature = "scip")]
#[test]
#[ignore = "requires the installed SCIP SDK library"]
fn scip_mps() -> Result<()> {
    compare_reader(crate::scip::round_trip_mps)
}

#[cfg(feature = "gurobi")]
#[test]
#[ignore = "requires the installed and licensed Gurobi SDK library"]
fn gurobi_mps() -> Result<()> {
    compare_reader(crate::gurobi::round_trip_mps)
}

#[cfg(feature = "copt")]
#[test]
#[ignore = "requires the installed and licensed COPT SDK library"]
fn copt_mps() -> Result<()> {
    compare_reader(crate::copt::round_trip_mps)
}

fn compare_reader(round_trip: fn(&CStr, &CStr) -> Result<()>) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let output = directory.path().join("exported.mps");
    let free_mps: String = FIXED_MPS
        .lines()
        .map(|line| {
            let indent = if line.starts_with(' ') { " " } else { "" };
            let fields = line.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
            format!(
                "{indent}{}\n",
                fields.replace("BANDN", "NEGATIVE_EQUALITY_RANGE")
            )
        })
        .collect();
    for (format, fixture) in [("fixed", FIXED_MPS), ("free", &free_mps)] {
        let input = directory.path().join(format!("{format}.mps"));
        fs::write(&input, fixture)?;
        round_trip(
            &CString::new(input.as_os_str().as_encoded_bytes())?,
            &CString::new(output.as_os_str().as_encoded_bytes())?,
        )
        .with_context(|| format!("native {format} MPS round trip"))?;
        let expected = miplib::read_model(&input, || false)?;
        let exported =
            miplib::read_model(&output, || false).context("parse the native MPS export")?;
        compare_models(&expected, &exported);
        fs::remove_file(&output)?;
    }
    Ok(())
}

fn compare_models(expected: &Model, exported: &Model) {
    assert_eq!(exported.sense, expected.sense, "objective direction");
    assert_eq!(
        exported.objective_offset, expected.objective_offset,
        "objective offset"
    );
    let expected_columns: BTreeSet<_> = expected
        .columns
        .iter()
        .map(|col| col.name.as_ref())
        .collect();
    let exported_columns: BTreeMap<_, _> = exported
        .columns
        .iter()
        .enumerate()
        .map(|(index, col)| (col.name.as_ref(), index))
        .collect();
    for (index, col) in expected.columns.iter().enumerate() {
        let exported_index = exported_columns[col.name.as_ref()];
        assert_eq!(&exported.columns[exported_index], col);
        assert_eq!(
            exported.objective[exported_index], expected.objective[index],
            "objective coefficient for {}",
            col.name
        );
    }

    assert_eq!(exported.rows.len(), expected.rows.len(), "row count");
    let exported_rows: BTreeMap<_, _> = exported
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| (row.name.as_ref(), index))
        .collect();
    let mut range_slacks = BTreeSet::new();
    for (index, row) in expected.rows.iter().enumerate() {
        let exported_index = exported_rows[row.name.as_ref()];
        let exported_row = &exported.rows[exported_index];
        let mut coefficients = BTreeMap::new();
        let mut slack = None;
        for (col, coefficient) in exported.matrix.row(exported_index) {
            let name = exported.columns[col].name.as_ref();
            if expected_columns.contains(name) {
                coefficients.insert(name, coefficient);
            } else {
                assert!(
                    slack.replace((col, coefficient)).is_none(),
                    "multiple extra columns in {}",
                    row.name
                );
            }
        }
        let expected_coefficients: BTreeMap<_, _> = expected
            .matrix
            .row(index)
            .map(|(col, coefficient)| (expected.columns[col].name.as_ref(), coefficient))
            .collect();
        assert_eq!(
            coefficients, expected_coefficients,
            "matrix row {}",
            row.name
        );

        let bounds = if let Some((col, coefficient)) = slack {
            // Gurobi can represent a ranged row as an equality with a bounded slack.
            let slack = &exported.columns[col];
            assert!(
                range_slacks.insert(col),
                "shared range slack {}",
                slack.name
            );
            assert_eq!(slack.kind, VariableKind::Continuous);
            assert_eq!(exported.objective[col], 0.0);
            assert!(slack.lower.is_finite() && slack.upper.is_finite());
            assert!(row.lower.is_finite() && row.lower < row.upper && row.upper.is_finite());
            assert_eq!(exported_row.lower, exported_row.upper);
            let first = exported_row.lower - coefficient * slack.lower;
            let last = exported_row.upper - coefficient * slack.upper;
            (first.min(last), first.max(last))
        } else {
            (exported_row.lower, exported_row.upper)
        };
        assert_eq!(bounds, (row.lower, row.upper), "bounds for {}", row.name);
    }
    assert_eq!(
        exported.columns.len(),
        expected.columns.len() + range_slacks.len(),
        "column count after projecting out range slacks"
    );
}
