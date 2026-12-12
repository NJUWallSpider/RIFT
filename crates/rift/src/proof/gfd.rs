use super::{
    compact::{append_entries, append_objective, checked_bound, packed_columns, row_entries},
    exact::{CLAIM_ROOTS, check_dimensions, lean_binary64, lean_bound},
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId, ModelId,
    bounds::{Finite, ObjectiveSense},
    miplib::{ExactModel, VariableKind},
};
use serde_json::{Value, json};
use std::fmt::Write as _;

const ROW_BLOCK_SIZE: usize = 512;

pub(super) struct Plan {
    pub module: String,
    pub source: String,
    pub hint: Value,
}

/// Retain the entire exact model and expose one column's interval as a relaxation.
/// Rows and the unneeded columns are protected data, but use compact definitions
/// which the slice theorem does not need to reduce.
pub(super) fn render(exact: &ExactModel, model_hash: ModelId) -> Result<Plan> {
    check_dimensions(exact)?;
    let mut support = exact
        .objective
        .iter()
        .enumerate()
        .filter(|(_, coefficient)| coefficient.as_ref() != "0");
    let (index, coefficient) = support
        .next()
        .context("the interval slice requires exactly one nonzero objective coefficient")?;
    ensure!(
        support.next().is_none(),
        "the interval slice requires exactly one nonzero objective coefficient"
    );
    let focus = &exact.columns[index];
    let integer = focus.kind == VariableKind::Integer;
    let module = format!("RIFTModel_{model_hash}");
    let namespace = format!("Rift.{module}");
    let mut source = format!(
        "import RIFTProof.PackedModel\nimport RIFTProof.Slice\n\n\
         set_option maxRecDepth 4096\n\n\
         namespace {namespace}\nnoncomputable section\n\n"
    );
    writeln!(source, "def focusIndex : Nat := {index}")?;
    writeln!(
        source,
        "def focusColumn : Variable := ⟨{}, {}, {integer}⟩",
        lean_bound(focus.lower.as_deref())?,
        lean_bound(focus.upper.as_deref())?,
    )?;
    let prefix = packed_columns(&exact.columns[..index])?;
    let suffix = packed_columns(&exact.columns[index + 1..])?;
    writeln!(
        source,
        "def prefixData : String := {}\ndef suffixData : String := {}",
        serde_json::to_string(&prefix)?,
        serde_json::to_string(&suffix)?,
    )?;

    for (block, start) in (0..exact.rows.len()).step_by(ROW_BLOCK_SIZE).enumerate() {
        let mut data = String::new();
        for row in start..(start + ROW_BLOCK_SIZE).min(exact.rows.len()) {
            let bounds = &exact.rows[row];
            write!(
                data,
                "{},{},",
                checked_bound(bounds.lower.as_deref())?,
                checked_bound(bounds.upper.as_deref())?,
            )?;
            append_entries(&mut data, exact, row_entries(exact, row))?;
            data.push('\n');
        }
        writeln!(
            source,
            "def rows{block} : List Row := PackedModel.rowBlock {}",
            serde_json::to_string(&data)?,
        )?;
    }

    source.push_str(
        "\ndef model : Mip where\n\
         \x20\x20columns := PackedModel.fixedColumns focusIndex prefixData ++ \
         (focusColumn :: PackedModel.columnBlock suffixData)\n\
         \x20\x20rows := [",
    );
    for block in 0..exact.rows.len().div_ceil(ROW_BLOCK_SIZE) {
        if block != 0 {
            source.push_str(", ");
        }
        write!(source, "rows{block}")?;
    }
    source.push_str("].flatten\n");
    append_objective(&mut source, exact)?;

    source.push_str(
        "\ndef slice : ColumnSlice where\n\
         \x20\x20index := focusIndex\n\
         \x20\x20column := focusColumn\n\
         \x20\x20objective := model.objective\n\
         \x20\x20offset := model.offset\n\
         \x20\x20sense := model.sense\n\n\
         theorem focusLookup : model.columns[slice.index]? = some slice.column :=\n\
         \x20\x20PackedModel.getElem?_fixedColumns_append focusIndex prefixData \
         focusColumn (PackedModel.columnBlock suffixData)\n\n\
         theorem sameObjective (x : Assignment) :\n\
         \x20\x20slice.CanonicalObjective x = model.CanonicalObjective x :=\n\
         \x20\x20ColumnSlice.canonicalObjective_eq rfl rfl rfl x\n\n\
         end\n",
    );
    writeln!(source, "end {namespace}")?;

    let sense = match exact.sense {
        ObjectiveSense::Minimize => "minimize",
        ObjectiveSense::Maximize => "maximize",
    };
    let hint = json!({
        "model_hash": model_hash,
        "model": {
            "columns": exact.columns.len(),
            "rows": exact.rows.len(),
            "nonzeros": exact.matrix.indices.len(),
        },
        "objective_sense": sense,
        "objective_offset": exact.objective_offset,
        "objective_support": [{"index": index, "coefficient": coefficient}],
        "slice": {
            "index": index,
            "name": focus.name,
            "lower": focus.lower,
            "upper": focus.upper,
            "integer": integer,
            "retained_rows": 0,
        },
    });
    Ok(Plan {
        module,
        source,
        hint,
    })
}

pub(super) fn claim(plan: &Plan, bound: Finite) -> Result<String> {
    let module = &plan.module;
    let namespace = format!("Rift.{module}");
    let source_hash = ArtifactId::of(plan.source.as_bytes());
    let bound = lean_binary64(bound);
    let mut target = format!(
        "import {module}\n\
         -- shared-model-source BLAKE3 {source_hash}\n\n\
         namespace Rift.Target\n\
         noncomputable section\n\n\
         def model : Mip := {namespace}.model\n\
         def slice : ColumnSlice := {namespace}.slice\n\
         def bound : ℚ := {bound}\n\n\
         def SliceVerified : Prop := slice.ValidLowerBound bound\n\n\
         theorem liftSlice (lowerBound : SliceVerified) : model.ValidLowerBound bound :=\n\
         \x20\x20ColumnSlice.lifts {namespace}.focusLookup {namespace}.sameObjective lowerBound\n"
    );
    // The ordinary Controller roots remain propositions about the full model.
    target.push_str(
        CLAIM_ROOTS
            .strip_suffix("end Rift.Target\n")
            .context("proof roots")?,
    );
    target.push_str("end\nend Rift.Target\n");
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_slice_rejects_multiple_nonzero_objective_terms() -> Result<()> {
        let mut model: ExactModel = serde_json::from_value(json!({
            "sense": "maximize",
            "objective_offset": "1/2",
            "objective": ["2", "0"],
            "columns": [
                {"name": "X", "lower": "0", "upper": "1", "kind": "integer"},
                {"name": "Y", "lower": "0", "upper": null, "kind": "continuous"},
            ],
            "rows": [{"name": "R", "lower": "0", "upper": "2"}],
            "matrix": {"offsets": [0, 2], "indices": [0, 1], "values": ["1", "1"]}
        }))?;
        let model_hash = ModelId::of(b"interval fixture");
        let plan = render(&model, model_hash)?;
        assert_eq!(plan.hint["objective_offset"], "1/2");
        assert_eq!(plan.hint["objective_sense"], "maximize");
        assert_eq!(plan.hint["objective_support"][0]["coefficient"], "2");

        model.objective[1] = "1".into();
        assert!(render(&model, model_hash).is_err());
        Ok(())
    }
}
