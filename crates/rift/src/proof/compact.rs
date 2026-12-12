use super::exact::{check_dimensions, lean_bound, lean_entries, lean_rational};
use anyhow::Result;
use rift_core::{
    ModelId,
    bounds::ObjectiveSense,
    miplib::{ExactColumn, ExactModel, VariableKind},
};
use std::{fmt::Write as _, ops::Range};

const COLUMN_CHUNK: usize = 128;
const ROW_CHUNK: usize = 16;
const ENTRY_CHUNK: usize = 256;
const DENSE_ROW: usize = 1024;
const ROW_MODULE_NNZ: usize = 15_000;
const PACKED_NAMESPACE: &str = "\nnamespace Rift.PackedData\nnoncomputable section\n";
const PACKED_END: &str = "\nend\nend Rift.PackedData\n";

pub(super) struct WitnessModel {
    pub source: String,
    pub modules: Vec<(String, String)>,
    pub column_starts: Vec<usize>,
    pub column_count: usize,
    pub rows: Vec<bool>,
}

pub(super) fn checked_bound(value: Option<&str>) -> Result<&str> {
    match value {
        Some(value) => {
            lean_rational(value)?;
            Ok(value)
        }
        None => Ok("-"),
    }
}

pub(super) fn packed_columns(columns: &[ExactColumn]) -> Result<String> {
    let mut text = String::new();
    for column in columns {
        writeln!(
            text,
            "{},{},{}",
            checked_bound(column.lower.as_deref())?,
            checked_bound(column.upper.as_deref())?,
            u8::from(column.kind == VariableKind::Integer),
        )?;
    }
    Ok(text)
}

pub(super) fn append_entries(
    text: &mut String,
    model: &ExactModel,
    indices: Range<usize>,
) -> Result<()> {
    for position in indices {
        let index = model.matrix.indices[position];
        let coefficient = &model.matrix.values[position];
        lean_rational(coefficient)?;
        write!(text, "{index}:{coefficient};")?;
    }
    Ok(())
}

pub(super) fn row_entries(model: &ExactModel, row: usize) -> Range<usize> {
    model.matrix.offsets[row]..model.matrix.offsets[row + 1]
}

pub(super) fn witness_model(model: &ExactModel, model_hash: ModelId) -> Result<WitnessModel> {
    check_dimensions(model)?;
    let new_module = || format!("import RIFTProof.PackedModel\n{PACKED_NAMESPACE}");
    let push_module = |modules: &mut Vec<(String, String)>, mut source: String| {
        let name = format!("RIFTModel_{model_hash}_w{}", modules.len());
        source.push_str(PACKED_END);
        modules.push((name, source));
    };
    let mut modules = Vec::new();
    let mut source = new_module();
    let mut column_starts = Vec::new();
    let mut rows = Vec::new();
    for (block, columns) in model.columns.chunks(COLUMN_CHUNK).enumerate() {
        let text = packed_columns(columns)?;
        writeln!(
            source,
            "def cols{block} : List Variable := packedColumns% {}",
            serde_json::to_string(&text)?,
        )?;
        column_starts.push(block * COLUMN_CHUNK);
    }
    push_module(&mut modules, source);

    let write_rows = |source: &mut String, block: usize, positions: Range<usize>| -> Result<()> {
        let mut text = String::new();
        for position in positions {
            let row = &model.rows[position];
            write!(
                text,
                "{},{},",
                checked_bound(row.lower.as_deref())?,
                checked_bound(row.upper.as_deref())?,
            )?;
            append_entries(&mut text, model, row_entries(model, position))?;
            text.push('\n');
        }
        writeln!(
            source,
            "def rows{block} : List Row := packedRows% {}",
            serde_json::to_string(&text)?,
        )?;
        Ok(())
    };
    let mut source = new_module();
    let mut module_cost = 0;
    let mut next = 0;
    while next < model.rows.len() {
        let block = rows.len();
        let entries = row_entries(model, next);
        let dense = entries.len() > DENSE_ROW;
        let end = if dense {
            next + 1
        } else {
            let end = (next + ROW_CHUNK).min(model.rows.len());
            ((next + 1)..end)
                .find(|index| row_entries(model, *index).len() > DENSE_ROW)
                .unwrap_or(end)
        };
        // Charge empty rows as well. Keep a single large row intact in its own
        // module so the witness checker still sees the original sparse row.
        let cost = (model.matrix.offsets[end] - model.matrix.offsets[next]).max(end - next);
        if module_cost > 0 && module_cost + cost > ROW_MODULE_NNZ {
            push_module(&mut modules, source);
            source = new_module();
            module_cost = 0;
        }
        if dense {
            writeln!(source, "def entries{block} : List (List (Nat × ℚ)) := [")?;
            for start in (entries.start..entries.end).step_by(ENTRY_CHUNK) {
                let mut text = String::new();
                append_entries(
                    &mut text,
                    model,
                    start..(start + ENTRY_CHUNK).min(entries.end),
                )?;
                writeln!(
                    source,
                    "  packedEntries% {},",
                    serde_json::to_string(&text)?,
                )?;
            }
            let row = &model.rows[next];
            writeln!(
                source,
                "]\ndef denseRow{block} : Row := ⟨{}, {}, entries{block}.flatten⟩\n\
                 def rows{block} : List Row := [denseRow{block}]",
                lean_bound(row.lower.as_deref())?,
                lean_bound(row.upper.as_deref())?,
            )?;
        } else {
            write_rows(&mut source, block, next..end)?;
        }
        rows.push(dense);
        module_cost += cost;
        next = end;
    }
    if module_cost > 0 {
        push_module(&mut modules, source);
    }
    let mut source = String::new();
    for (name, _) in &modules {
        writeln!(source, "import {name}")?;
    }
    source.push_str(PACKED_NAMESPACE);
    write_block_suffixes(
        &mut source,
        "Variable",
        "cols",
        "columnTail",
        column_starts.len(),
    )?;
    write_block_suffixes(&mut source, "Row", "rows", "rowTail", rows.len())?;
    source.push_str(
        "def columnBlocks := columnTail0\ndef rowBlocks := rowTail0\n\
         def model : Mip where\n  columns := columnBlocks.flatten\n  rows := rowBlocks.flatten\n",
    );
    append_objective(&mut source, model)?;
    source.push_str(PACKED_END);
    Ok(WitnessModel {
        source,
        modules,
        column_starts,
        column_count: model.columns.len(),
        rows,
    })
}

pub(super) fn append_objective(source: &mut String, model: &ExactModel) -> Result<()> {
    source.push_str("  objective := [");
    lean_entries(source, model.objective.iter().map(Box::as_ref).enumerate())?;
    let sense = match model.sense {
        ObjectiveSense::Minimize => "minimize",
        ObjectiveSense::Maximize => "maximize",
    };
    writeln!(
        source,
        "]\n  offset := {}\n  sense := .{sense}",
        lean_rational(&model.objective_offset)?,
    )?;
    Ok(())
}

fn write_block_suffixes(
    source: &mut String,
    element: &str,
    block_name: &str,
    tail_name: &str,
    count: usize,
) -> Result<()> {
    writeln!(
        source,
        "def {tail_name}{count} : List (List {element}) := []"
    )?;
    for block in (0..count).rev() {
        writeln!(
            source,
            "def {tail_name}{block} := {block_name}{block} :: {tail_name}{}",
            block + 1,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rift_core::miplib::{CsrMatrix, ExactRow};

    #[test]
    fn witness_model_modules_keep_row_and_entry_block_order() -> Result<()> {
        let dense = ROW_MODULE_NNZ / 2;
        let model = ExactModel {
            sense: ObjectiveSense::Minimize,
            objective_offset: "11/8".into(),
            objective: vec!["0".into(); dense],
            columns: (0..dense)
                .map(|index| ExactColumn {
                    name: format!("X{index}").into(),
                    sol_name: None,
                    lower: None,
                    upper: None,
                    kind: VariableKind::Continuous,
                })
                .collect(),
            rows: (0..3)
                .map(|index| ExactRow {
                    name: format!("R{index}").into(),
                    lower: None,
                    upper: Some("1".into()),
                })
                .collect(),
            matrix: CsrMatrix {
                offsets: vec![0, dense, dense + 1, 2 * dense + 1],
                indices: (0..dense).chain([0]).chain(0..dense).collect(),
                values: vec!["-3/7".into(); 2 * dense + 1],
            },
        };
        let model_hash = ModelId::of(b"module order");
        let packed = witness_model(&model, model_hash)?;

        assert_eq!(packed.modules.len(), 3);
        assert_eq!(packed.rows, [true, false, true]);
        for (index, (name, _)) in packed.modules.iter().enumerate() {
            assert_eq!(name, &format!("RIFTModel_{model_hash}_w{index}"));
            assert!(packed.source.contains(&format!("import {name}\n")));
        }
        assert!(packed.modules[0].1.contains("def cols0"));
        assert!(packed.modules[1].1.contains("def entries0"));
        assert!(packed.modules[1].1.contains("def rows1"));
        assert!(packed.modules[2].1.contains("def entries2"));
        assert!(packed.modules[2].1.contains("def rows2"));
        assert!(
            packed
                .source
                .contains("def rowTail3 : List (List Row) := []")
        );
        assert!(packed.source.contains("def rowTail2 := rows2 :: rowTail3"));
        assert!(packed.source.contains("def rowTail1 := rows1 :: rowTail2"));
        assert!(packed.source.contains("def rowTail0 := rows0 :: rowTail1"));
        Ok(())
    }
}
