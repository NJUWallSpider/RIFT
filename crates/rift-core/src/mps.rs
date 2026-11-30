use crate::{
    ModelId,
    arithmetic::CompensatedSum,
    model::{Column, CsrMatrix, Model, ObjectiveSense, Row, VariableKind},
};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufRead, BufReader},
    path::Path,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MpsError {
    #[error("cannot read MPS: {0}")]
    Io(#[from] io::Error),
    #[error("MPS line {line}: {message}")]
    Invalid { line: usize, message: String },
    #[error("MPS line {line}: unsupported model feature {feature}")]
    Unsupported { line: usize, feature: String },
    #[error("MPS parsing interrupted")]
    Interrupted,
}

pub fn parse_path(path: impl AsRef<Path>) -> Result<Model, MpsError> {
    parse(BufReader::new(File::open(path)?))
}

pub fn parse(input: impl BufRead) -> Result<Model, MpsError> {
    parse_until(input, || false)
}

/// Parses and hashes the same bytes, with cooperative interruption for large inputs.
pub fn parse_until(
    mut input: impl BufRead,
    mut interrupted: impl FnMut() -> bool,
) -> Result<Model, MpsError> {
    let mut parser = Parser::default();
    let mut line = String::new();
    let mut hash = blake3::Hasher::new();
    while input.read_line(&mut line)? != 0 {
        if parser.line.is_multiple_of(4096) && interrupted() {
            return Err(MpsError::Interrupted);
        }
        hash.update(line.as_bytes());
        parser.line += 1;
        parser.card(line.trim_end_matches(['\r', '\n']))?;
        line.clear();
    }
    parser.finish(ModelId(hash.finalize()), interrupted)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    #[default]
    Start,
    Name,
    ObjSense,
    ObjName,
    Rows,
    Columns,
    Rhs,
    Ranges,
    Bounds,
    End,
}

impl Section {
    fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "NAME" => Self::Name,
            "OBJSENSE" => Self::ObjSense,
            "OBJNAME" => Self::ObjName,
            "ROWS" => Self::Rows,
            "COLUMNS" => Self::Columns,
            "RHS" => Self::Rhs,
            "RANGES" => Self::Ranges,
            "BOUNDS" => Self::Bounds,
            "ENDATA" => Self::End,
            _ => return None,
        })
    }
}

#[derive(Default)]
struct Parser {
    line: usize,
    section: Section,
    visited: u16,
    name: Box<str>,
    sense: Option<ObjectiveSense>,
    objective_row: Option<Box<str>>,
    integer_marker: bool,
    rows: Vec<RawRow>,
    row_names: HashMap<Box<str>, usize>,
    columns: Vec<RawColumn>,
    column_names: HashMap<Box<str>, usize>,
    rhs_group: Option<Box<str>>,
    range_group: Option<Box<str>>,
    bound_group: Option<Box<str>>,
}

struct RawRow {
    name: Box<str>,
    kind: RowKind,
    rhs: Option<f64>,
    range: Option<f64>,
    entries: Vec<(usize, f64)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Free,
    Equal,
    Less,
    Greater,
}

struct RawColumn {
    column: Column,
    marker: bool,
    lower_set: bool,
    upper_set: bool,
}

impl Parser {
    fn invalid(&self, message: impl Into<String>) -> MpsError {
        MpsError::Invalid {
            line: self.line,
            message: message.into(),
        }
    }

    fn unsupported(&self, feature: impl Into<String>) -> MpsError {
        MpsError::Unsupported {
            line: self.line,
            feature: feature.into(),
        }
    }

    fn card(&mut self, line: &str) -> Result<(), MpsError> {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with(['*', '$']) {
            return Ok(());
        }
        let mut words = [""; 7];
        let count = line
            .split_ascii_whitespace()
            .take_while(|word| !word.starts_with('$'))
            .take(words.len())
            .enumerate()
            .map(|(i, word)| words[i] = word)
            .count();
        let words = &words[..count];
        let first = words[0];
        let at_start = line.len() == trimmed.len();
        if self.section == Section::End {
            return Err(self.invalid("unexpected data after ENDATA"));
        }
        if let Some(next) = Section::from_word(first) {
            let has_inline_value =
                matches!(next, Section::Name | Section::ObjSense | Section::ObjName);
            if count == 1 || (has_inline_value && at_start && self.section < Section::Rows) {
                return self.start_section(next, &words[1..]);
            }
        }
        if (at_start || count == 1)
            && matches!(
                first,
                "QSECTION"
                    | "QMATRIX"
                    | "QUADOBJ"
                    | "QCMATRIX"
                    | "QOBJ"
                    | "QCSECTION"
                    | "NLCONS"
                    | "SOS"
                    | "SOS1"
                    | "SOS2"
                    | "SETS"
                    | "INDICATORS"
                    | "GENCONS"
                    | "PWLOBJ"
                    | "CSECTION"
                    | "CONE"
                    | "SCENARIOS"
                    | "MULTIOBJ"
                    | "OBJN"
            )
        {
            return Err(self.unsupported(first));
        }

        let fixed = fixed_fields(line);
        match self.section {
            Section::ObjSense => self.set_sense(words),
            Section::ObjName => {
                if let Some(["", name, "", "", "", ""]) = fixed
                    && !name.is_empty()
                {
                    return self.set_objective_row(&[name]);
                }
                self.set_objective_row(words)
            }
            Section::Rows => self.row(words, fixed),
            Section::Columns => self.column(words, fixed),
            Section::Rhs | Section::Ranges => self.row_values(words, fixed),
            Section::Bounds => self.bound(words, fixed),
            _ => Err(self.invalid(format!("expected an MPS section, found {first:?}"))),
        }
    }

    fn start_section(&mut self, section: Section, args: &[&str]) -> Result<(), MpsError> {
        let bit = 1 << section as u16;
        let reordered_objective = section == Section::ObjSense && self.section == Section::ObjName;
        if self.visited & bit != 0 || (section < self.section && !reordered_objective) {
            return Err(self.invalid(format!("duplicate or out-of-order section {section:?}")));
        }
        if (self.section == Section::ObjSense && self.sense.is_none())
            || (self.section == Section::ObjName && self.objective_row.is_none())
        {
            return Err(self.invalid(format!("missing value in {:?}", self.section)));
        }
        if self.integer_marker {
            return Err(self.invalid("missing INTEND for integer columns"));
        }
        self.section = section;
        self.visited |= bit;
        match section {
            Section::Name => match args {
                [] => Ok(()),
                [name] | [name, "FREE"] => {
                    self.name = (*name).into();
                    Ok(())
                }
                _ => Err(self.invalid("invalid NAME record")),
            },
            Section::ObjSense if !args.is_empty() => self.set_sense(args),
            Section::ObjName if !args.is_empty() => self.set_objective_row(args),
            _ => Ok(()),
        }
    }

    fn set_sense(&mut self, args: &[&str]) -> Result<(), MpsError> {
        self.sense = match (self.sense, args) {
            (None, ["MIN" | "MINIMIZE" | "Minimize" | "min"]) => Some(ObjectiveSense::Minimize),
            (None, ["MAX" | "MAXIMIZE" | "Maximize" | "max"]) => Some(ObjectiveSense::Maximize),
            _ => return Err(self.invalid("expected one MIN or MAX objective sense")),
        };
        Ok(())
    }

    fn set_objective_row(&mut self, args: &[&str]) -> Result<(), MpsError> {
        match args {
            [name] if self.objective_row.is_none() => {
                self.objective_row = Some((*name).into());
                Ok(())
            }
            _ => Err(self.invalid("expected a single OBJNAME")),
        }
    }

    fn row(&mut self, words: &[&str], fixed: Option<[&str; 6]>) -> Result<(), MpsError> {
        let (code, name) = match (fixed, words) {
            (Some([code, name, "", "", "", ""]), _) if !code.is_empty() && !name.is_empty() => {
                (code, name)
            }
            (_, [code, name]) => (*code, *name),
            (_, ["N", ..]) => return Err(self.unsupported("multiple objective attributes")),
            _ => return Err(self.invalid("expected a row type and name")),
        };
        let kind = match code {
            "N" => RowKind::Free,
            "E" => RowKind::Equal,
            "L" => RowKind::Less,
            "G" => RowKind::Greater,
            _ => return Err(self.unsupported(format!("row type {code:?}"))),
        };
        if self.row_names.contains_key(name) {
            return Err(self.invalid(format!("duplicate row {name:?}")));
        }
        self.row_names.insert(name.into(), self.rows.len());
        self.rows.push(RawRow {
            name: name.into(),
            kind,
            rhs: None,
            range: None,
            entries: Vec::new(),
        });
        Ok(())
    }

    fn column(&mut self, words: &[&str], fixed: Option<[&str; 6]>) -> Result<(), MpsError> {
        let marker = match (fixed, words) {
            (Some(["", _, "'MARKER'", "", marker, ""]), _) => Some(marker),
            (_, [_, "'MARKER'", marker]) => Some(*marker),
            _ => None,
        };
        if let Some(marker) = marker {
            self.integer_marker = match (self.integer_marker, marker) {
                (false, "'INTORG'") => true,
                (true, "'INTEND'") => false,
                _ => return Err(self.invalid(format!("unexpected integer marker {marker:?}"))),
            };
            return Ok(());
        }

        let data = pair_card(words, fixed, true)
            .ok_or_else(|| self.invalid("expected a column name and up to two row/value pairs"))?;
        let index = match self.column_names.get(data.name) {
            Some(&index) => {
                if self.integer_marker != self.columns[index].marker {
                    return Err(self.invalid(format!(
                        "column {:?} occurs both inside and outside integer markers",
                        data.name
                    )));
                }
                index
            }
            None => {
                let index = self.columns.len();
                self.column_names.insert(data.name.into(), index);
                self.columns.push(RawColumn {
                    column: Column {
                        name: data.name.into(),
                        lower: 0.0,
                        upper: f64::INFINITY,
                        kind: if self.integer_marker {
                            VariableKind::Integer
                        } else {
                            VariableKind::Continuous
                        },
                    },
                    marker: self.integer_marker,
                    lower_set: false,
                    upper_set: false,
                });
                index
            }
        };
        for (name, number) in data.pairs.into_iter().flatten() {
            let row = self.row_index(name)?;
            let value = self.number(number)?;
            if value != 0.0 {
                self.rows[row].entries.push((index, value));
            }
        }
        Ok(())
    }

    fn row_values(&mut self, words: &[&str], fixed: Option<[&str; 6]>) -> Result<(), MpsError> {
        let data = pair_card(words, fixed, false)
            .ok_or_else(|| self.invalid("expected one or two row/value pairs"))?;
        let group = if self.section == Section::Rhs {
            &mut self.rhs_group
        } else {
            &mut self.range_group
        };
        if !select_group(group, data.name) {
            return Err(self.unsupported(format!("multiple {:?} vectors", self.section)));
        }
        for (name, number) in data.pairs.into_iter().flatten() {
            let index = self.row_index(name)?;
            let number = self.number(number)?;
            let row = &mut self.rows[index];
            let target = if self.section == Section::Rhs {
                &mut row.rhs
            } else {
                if row.kind == RowKind::Free {
                    return Err(self.invalid(format!("range on free row {name:?}")));
                }
                &mut row.range
            };
            if target.replace(number).is_some() {
                return Err(
                    self.invalid(format!("duplicate {:?} value for {name:?}", self.section))
                );
            }
        }
        Ok(())
    }

    fn bound(&mut self, words: &[&str], fixed: Option<[&str; 6]>) -> Result<(), MpsError> {
        let code = words[0];
        let needs_value = match code {
            "LO" | "UP" | "FX" | "LI" | "UI" => true,
            "FR" | "MI" | "PL" | "BV" => false,
            "SC" | "SI" => return Err(self.unsupported(format!("bound type {code}"))),
            _ => return Err(self.invalid(format!("unknown bound type {code:?}"))),
        };
        let (group, name, number) = match (fixed, words) {
            (Some([c, group, name, number, "", ""]), _)
                if c == code && !name.is_empty() && is_single_word(number) =>
            {
                (group, name, number)
            }
            (_, [_, group, name, number]) => (*group, *name, *number),
            (_, [_, name, number]) if needs_value => ("", *name, *number),
            (_, [_, group, name]) => (*group, *name, ""),
            (_, [_, name]) if !needs_value => ("", *name, ""),
            _ => return Err(self.invalid("invalid BOUNDS record")),
        };
        if !select_group(&mut self.bound_group, group) {
            return Err(self.unsupported("multiple BOUNDS vectors"));
        }
        let index = self
            .column_names
            .get(name)
            .copied()
            .ok_or_else(|| self.invalid(format!("unknown column {name:?}")))?;
        let value = if !number.is_empty() || needs_value {
            self.number(number)?
        } else {
            0.0
        };
        let (lower, upper) = match code {
            "LO" | "LI" => (Some(value), None),
            "UP" | "UI" => (None, Some(value)),
            "FX" => (Some(value), Some(value)),
            "FR" => (Some(f64::NEG_INFINITY), Some(f64::INFINITY)),
            "MI" => (Some(f64::NEG_INFINITY), None),
            "PL" => (None, Some(f64::INFINITY)),
            "BV" => (Some(0.0), Some(1.0)),
            _ => unreachable!(),
        };
        let column = &mut self.columns[index];
        if let Some(lower) = lower {
            column.column.lower = lower;
            column.lower_set = true;
        }
        if let Some(upper) = upper {
            column.column.upper = upper;
            column.upper_set = true;
        }
        if matches!(code, "BV" | "LI" | "UI") {
            column.column.kind = VariableKind::Integer;
        }
        Ok(())
    }

    fn row_index(&self, name: &str) -> Result<usize, MpsError> {
        self.row_names
            .get(name)
            .copied()
            .ok_or_else(|| self.invalid(format!("unknown row {name:?}")))
    }

    fn number(&self, word: &str) -> Result<f64, MpsError> {
        let parsed: Result<f64, _> = if word.contains(['D', 'd']) {
            word.replace(['D', 'd'], "e").parse()
        } else {
            word.parse()
        };
        let value = parsed.map_err(|_| self.invalid(format!("invalid number {word:?}")))?;
        if !value.is_finite() {
            return Err(self.invalid(format!("non-finite or overflowing number {word:?}")));
        }
        if value == 0.0
            && word
                .split(['E', 'e', 'D', 'd'])
                .next()
                .is_some_and(|significand| significand.bytes().any(|b| matches!(b, b'1'..=b'9')))
        {
            return Err(self.invalid(format!("underflowing number {word:?}")));
        }
        Ok(value)
    }

    fn finish(
        mut self,
        id: ModelId,
        mut interrupted: impl FnMut() -> bool,
    ) -> Result<Model, MpsError> {
        let mandatory = (1 << Section::Rows as u16)
            | (1 << Section::Columns as u16)
            | (1 << Section::End as u16);
        if self.visited & mandatory != mandatory {
            return Err(self.invalid("ROWS, COLUMNS and ENDATA are required"));
        }
        let objective = if let Some(ref name) = self.objective_row {
            let index = self.row_index(name)?;
            if self.rows[index].kind != RowKind::Free {
                return Err(self.invalid(format!("objective row {name:?} must have type N")));
            }
            Some(index)
        } else {
            self.rows.iter().position(|row| row.kind == RowKind::Free)
        };
        let columns: Vec<_> = std::mem::take(&mut self.columns)
            .into_iter()
            .map(|mut raw| {
                if raw.marker && !raw.lower_set && !raw.upper_set {
                    raw.column.upper = 1.0;
                }
                if !raw.lower_set && raw.column.upper < 0.0 {
                    raw.column.lower = f64::NEG_INFINITY;
                }
                raw.column
            })
            .collect();
        let mut model = Model {
            id,
            name: std::mem::take(&mut self.name),
            sense: self.sense.unwrap_or_default(),
            objective_offset: 0.0,
            objective: vec![0.0; columns.len()],
            columns,
            rows: Vec::with_capacity(self.rows.len()),
            matrix: CsrMatrix {
                offsets: vec![0],
                indices: Vec::new(),
                values: Vec::new(),
            },
        };
        for (index, mut raw) in std::mem::take(&mut self.rows).into_iter().enumerate() {
            if index.is_multiple_of(256) && interrupted() {
                return Err(MpsError::Interrupted);
            }
            let rhs = raw.rhs.unwrap_or(0.0);
            if Some(index) == objective {
                model.objective_offset = -rhs;
                self.merge_entries(&mut raw.entries, &raw.name, |column, value| {
                    model.objective[column] = value;
                })?;
            }
            if raw.kind == RowKind::Free {
                continue;
            }
            let (lower, upper) = row_bounds(raw.kind, rhs, raw.range)
                .ok_or_else(|| self.invalid(format!("range overflows on row {:?}", raw.name)))?;
            self.merge_entries(&mut raw.entries, &raw.name, |column, value| {
                model.matrix.indices.push(column);
                model.matrix.values.push(value);
            })?;
            model.matrix.offsets.push(model.matrix.values.len());
            model.rows.push(Row {
                name: raw.name,
                lower,
                upper,
            });
        }
        Ok(model)
    }

    fn merge_entries(
        &self,
        row: &mut [(usize, f64)],
        name: &str,
        mut insert: impl FnMut(usize, f64),
    ) -> Result<(), MpsError> {
        if !row.is_sorted_by_key(|&(column, _)| column) {
            row.sort_by_key(|&(column, _)| column);
        }
        for entries in row.chunk_by(|a, b| a.0 == b.0) {
            let (column, mut value) = entries[0];
            if entries.len() > 1 {
                let mut sum = CompensatedSum::default();
                for &(_, coefficient) in entries {
                    sum.add(coefficient);
                }
                value = sum.value();
                if !value.is_finite() {
                    return Err(
                        self.invalid(format!("duplicate coefficients overflow on {name:?}"))
                    );
                }
            }
            if value != 0.0 {
                insert(column, value);
            }
        }
        Ok(())
    }
}

fn select_group(selected: &mut Option<Box<str>>, name: &str) -> bool {
    // An omitted fixed-format group name continues the active vector.
    if name.is_empty() {
        return true;
    }
    selected.get_or_insert_with(|| name.into()).as_ref() == name
}

fn row_bounds(kind: RowKind, rhs: f64, range: Option<f64>) -> Option<(f64, f64)> {
    Some(match (kind, range) {
        (RowKind::Equal, None) => (rhs, rhs),
        (RowKind::Less, None) => (f64::NEG_INFINITY, rhs),
        (RowKind::Greater, None) => (rhs, f64::INFINITY),
        (RowKind::Less, Some(r)) => (finite(rhs - r.abs())?, rhs),
        (RowKind::Greater, Some(r)) => (rhs, finite(rhs + r.abs())?),
        (RowKind::Equal, Some(r)) if r < 0.0 => (finite(rhs + r)?, rhs),
        (RowKind::Equal, Some(r)) => (rhs, finite(rhs + r)?),
        (RowKind::Free, _) => unreachable!(),
    })
}

fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

struct PairCard<'a> {
    name: &'a str,
    pairs: [Option<(&'a str, &'a str)>; 2],
}

fn pair_card<'a>(
    words: &[&'a str],
    fixed: Option<[&'a str; 6]>,
    is_column: bool,
) -> Option<PairCard<'a>> {
    if let Some(["", name, r1, a1, r2, a2]) = fixed
        && (!is_column || !name.is_empty())
        && !r1.is_empty()
        && !a1.is_empty()
        && is_single_word(a1)
        && is_single_word(a2)
        && (r2.is_empty() == a2.is_empty())
    {
        return Some(PairCard {
            name,
            pairs: [Some((r1, a1)), (!r2.is_empty()).then_some((r2, a2))],
        });
    }
    let (name, pairs) = match words {
        [name] if is_column => (*name, [None, None]),
        [name, r1, a1] => (*name, [Some((*r1, *a1)), None]),
        [name, r1, a1, r2, a2] => (*name, [Some((*r1, *a1)), Some((*r2, *a2))]),
        [r1, a1] if !is_column => ("", [Some((*r1, *a1)), None]),
        [r1, a1, r2, a2] if !is_column => ("", [Some((*r1, *a1)), Some((*r2, *a2))]),
        _ => return None,
    };
    Some(PairCard { name, pairs })
}

fn is_single_word(field: &str) -> bool {
    !field.bytes().any(|b| b.is_ascii_whitespace())
}

/// Fixed MPS may have embedded spaces in names or an empty vector-name field.
fn fixed_fields(line: &str) -> Option<[&str; 6]> {
    let field = |start: usize, end: usize| {
        line.get(start.min(line.len())..end.min(line.len()))
            .map(str::trim_ascii)
    };
    for (start, end) in [(0, 1), (3, 4), (12, 14), (22, 24), (36, 39), (47, 49)] {
        if !field(start, end)?.is_empty() {
            return None;
        }
    }
    let tail = field(61, line.len())?;
    if !tail.is_empty() && !tail.starts_with('$') {
        return None;
    }
    Some([
        field(1, 3)?,
        field(4, 12)?,
        field(14, 22)?,
        field(24, 36)?,
        field(39, 47)?,
        field(49, 61)?,
    ])
}
