//! Exact comparison of two rift-linear streams. Index original row locations,
//! not their coefficients. At most one pair of sparse rows is live at a time.
use anyhow::{Context, Result, bail, ensure};
use num_rational::BigRational;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Seek},
    os::unix::fs::FileExt,
    path::Path,
};

#[derive(Serialize)]
pub(crate) struct Match {
    columns: usize,
    rows: usize,
    variable_map: Vec<usize>,
}

// Borrow unescaped coefficients directly from the JSON line. The common
// integer and canonical fraction paths need no bignum allocations.
#[derive(Deserialize)]
struct Number<'a>(#[serde(borrow)] Cow<'a, str>);

impl Number<'_> {
    fn validate(&self) -> Result<bool> {
        let s = &self.0;
        let (num, den) = s.split_once('/').unwrap_or((s, "1"));
        let digits = num.strip_prefix('-').unwrap_or(num);
        ensure!(
            !digits.is_empty()
                && !den.is_empty()
                && !den.starts_with('0')
                && digits
                    .bytes()
                    .chain(den.bytes())
                    .all(|b| b.is_ascii_digit()),
            "expected exact fraction, got {s:?}"
        );
        Ok(digits.bytes().any(|b| b != b'0'))
    }

    fn exact(&self) -> Result<BigRational> {
        self.validate()?;
        Ok(self.0.parse()?)
    }

    fn same(&self, other: &Self) -> Result<bool> {
        fn canonical(s: &str) -> &str {
            s.strip_suffix("/1").unwrap_or(s)
        }
        Ok(canonical(&self.0) == canonical(&other.0) || self.exact()? == other.exact()?)
    }
}

type Terms<'a> = Vec<(usize, Number<'a>)>;
type Header = (String, u8, String, String, usize, usize);
type Column = (String, String, String, Option<String>, Option<String>);
type Row<'a> = (String, String, String, Number<'a>, Terms<'a>);

struct Stream {
    input: BufReader<File>,
    line: String,
}

impl Stream {
    fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            input: BufReader::new(File::open(path)?),
            line: String::new(),
        })
    }

    fn next(&mut self) -> Result<&str> {
        self.line.clear();
        ensure!(
            self.input.read_line(&mut self.line)? > 0,
            "unexpected end of linear model"
        );
        Ok(&self.line)
    }

    fn record<'a, T: Deserialize<'a>>(&'a mut self) -> Result<T> {
        Ok(serde_json::from_str(self.next()?)?)
    }

    fn header(&mut self) -> Result<(String, BigRational, usize, usize)> {
        let (tag, version, sense, offset, n, m): Header = self.record()?;
        ensure!(
            tag == "rift-linear" && version == 1,
            "unsupported model version"
        );
        ensure!(
            matches!(sense.as_str(), "min" | "max"),
            "invalid objective sense"
        );
        Ok((sense, Number(offset.into()).exact()?, n, m))
    }

    fn column(&mut self) -> Result<(String, Domain)> {
        let (tag, name, kind, lo, hi): Column = self.record()?;
        ensure!(tag == "c" && name_ok(&name), "invalid column {name}");
        ensure!(
            matches!(kind.as_str(), "int" | "real"),
            "unsupported domain for column {name}"
        );
        let bound = |s: String| Number(s.into()).exact();
        Ok((
            name,
            (kind, lo.map(bound).transpose()?, hi.map(bound).transpose()?),
        ))
    }

    fn end(&mut self) -> Result<()> {
        ensure!(
            self.input.fill_buf()?.is_empty(),
            "unexpected trailing records"
        );
        Ok(())
    }
}

type Domain = (String, Option<BigRational>, Option<BigRational>);

fn name_ok(s: &str) -> bool {
    !s.is_empty() && !s.bytes().any(|b| b.is_ascii_control())
}

struct Columns {
    names: Vec<String>,
    order: Vec<usize>,
    positions: Vec<usize>,
}

impl Columns {
    fn read(a: &mut Stream, n: usize, b: &mut Stream, count: usize) -> Result<Self> {
        // Grow only in response to actual records, never to declared dimensions.
        let mut domains = HashMap::new();
        let mut names = Vec::new();
        for i in 0..n {
            let (name, domain) = a.column()?;
            ensure!(
                domains.insert(name.clone(), (i, domain)).is_none(),
                "duplicate column {name}"
            );
            names.push(name);
        }
        let mut order = Vec::new();
        for _ in 0..count {
            let (name, domain) = b.column()?;
            let Some((index, original)) = domains.remove(&name) else {
                bail!("extra or duplicate column {name}");
            };
            ensure!(
                domain == original,
                "column {name} domain: MPS={original:?}, Lean={domain:?}"
            );
            order.push(index);
        }
        if let Some(name) = domains.keys().next() {
            bail!("missing column {name}");
        }
        Ok(Self {
            names,
            order,
            positions: vec![usize::MAX; n],
        })
    }

    fn terms(&mut self, row: Option<&str>, original: &Terms<'_>, actual: &Terms<'_>) -> Result<()> {
        const EMPTY: usize = usize::MAX;
        const MATCHED: usize = usize::MAX - 1;
        let location = |i: usize| match row {
            Some(r) => format!("row {r}, column {}", self.names[i]),
            None => format!("column {} objective", self.names[i]),
        };
        for (pos, (j, value)) in actual.iter().enumerate() {
            let Some(&i) = self.order.get(*j) else {
                bail!("invalid column index {j}")
            };
            let slot = &mut self.positions[i];
            ensure!(*slot == EMPTY, "duplicate term for {}", location(i));
            ensure!(value.validate()?, "zero term for {}", location(i));
            *slot = pos;
        }
        for (i, expected) in original {
            let Some(slot) = self.positions.get_mut(*i) else {
                bail!("invalid column index {i}")
            };
            ensure!(*slot != MATCHED, "duplicate term for {}", location(*i));
            ensure!(expected.validate()?, "zero term for {}", location(*i));
            ensure!(
                *slot != EMPTY,
                "{}: MPS={}, Lean=0",
                location(*i),
                expected.0
            );
            let value = &actual[*slot].1;
            ensure!(
                expected.same(value)?,
                "{}: MPS={}, Lean={}",
                location(*i),
                expected.0,
                value.0
            );
            *slot = MATCHED;
        }
        for (j, value) in actual {
            let i = self.order[*j];
            ensure!(
                self.positions[i] == MATCHED,
                "{}: MPS=0, Lean={}",
                location(i),
                value.0
            );
            self.positions[i] = EMPTY;
        }
        Ok(())
    }
}

fn check_row(row: &Row<'_>) -> Result<()> {
    ensure!(
        row.0 == "r" && name_ok(&row.1) && matches!(row.2.as_str(), "E" | "G" | "L"),
        "invalid row {}",
        row.1
    );
    row.3.validate()?;
    Ok(())
}

pub(crate) fn match_files(original: &Path, expanded: &Path) -> Result<Match> {
    let mut a = Stream::open(original)?;
    let mut b = Stream::open(expanded)?;
    let (sense, offset, n, m) = a.header()?;
    let (s, k, cols, rows) = b.header()?;
    ensure!(
        (sense.as_str(), &offset) == (s.as_str(), &k),
        "objective sense/offset: MPS={sense} {offset}, Lean={s} {k}"
    );
    let mut columns = Columns::read(&mut a, n, &mut b, cols)?;
    let (tag, costs): (String, Terms) = a.record()?;
    let (other, weights): (String, Terms) = b.record()?;
    ensure!(tag == "o" && other == "o", "expected objective");
    columns.terms(None, &costs, &weights)?;

    let mut index = HashMap::new();
    let mut offset = a.input.stream_position()?;
    for _ in 0..m {
        let line = a.next()?;
        // Decode only the name here. Validate the entire record when matched.
        let (_, rest) = line.split_once(',').context("invalid original row")?;
        let name = String::deserialize(&mut serde_json::Deserializer::from_str(rest))?;
        ensure!(
            index.insert(name.clone(), (offset, line.len())).is_none(),
            "duplicate original row {name}"
        );
        offset += line.len() as u64;
    }
    a.end()?;
    let mut buf = Vec::new();
    for _ in 0..rows {
        let actual: Row = b.record()?;
        check_row(&actual)?;
        let key = &actual.1;
        let Some((start, size)) = index.remove(key) else {
            bail!("extra or duplicate row {key}")
        };
        buf.resize(size, 0);
        a.input.get_ref().read_exact_at(&mut buf, start)?;
        let expected: Row = serde_json::from_slice(&buf)?;
        check_row(&expected)?;
        ensure!(expected.1 == *key, "unexpected original row {key}");
        if expected.2 != actual.2 || !expected.3.same(&actual.3)? {
            let hint = if expected.2 == actual.2 {
                String::new()
            } else {
                let ctor = match expected.2.as_str() {
                    "G" => ".ge",
                    "L" => ".le",
                    _ => ".eq",
                };
                format!(". To preserve the MPS row, use {ctor} with the original coefficients.")
            };
            bail!(
                "row {key}: MPS={} {}, Lean={} {}{hint}",
                expected.2,
                expected.3.exact()?,
                actual.2,
                actual.3.exact()?
            );
        }
        columns.terms(Some(key), &expected.4, &actual.4)?;
    }
    b.end()?;
    if let Some(key) = index.keys().next() {
        bail!("missing row {key}");
    }
    Ok(Match {
        columns: n,
        rows: m,
        variable_map: columns.order,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn compare(a: &str, b: &str) -> Result<(usize, Vec<usize>)> {
        let dir = tempfile::tempdir()?;
        let original = dir.path().join("original");
        let expanded = dir.path().join("expanded");
        std::fs::write(&original, a)?;
        std::fs::write(&expanded, b)?;
        let result = match_files(&original, &expanded)?;
        Ok((result.rows, result.variable_map))
    }
    const REF: &str = r#"["rift-linear",1,"max","-1/2",2,2]
["c","x","real",null,"2"]
["c","z","int","0","1"]
["o",[[0,"1"]]]
["r","a","E","0",[[0,"4"],[1,"-13/17"]]]
["r","b","G","-1",[]]
"#;
    const LEAN: &str = r#"["rift-linear",1,"max","-1/2",2,2]
["c","z","int","0/1","1/1"]
["c","x","real",null,"2/1"]
["o",[[1,"1/1"]]]
["r","b","G","-1/1",[]]
["r","a","E","0/1",[[0,"-13/17"],[1,"4/1"]]]
"#;
    #[test]
    fn matches_permutations_and_rejects_every_discrepancy() {
        assert_eq!(compare(REF, LEAN).unwrap(), (2, vec![1, 0]));
        for (from, to) in [
            ("max", "min"),
            ("-1/2", "-1/2/1"),
            ("null", "\"0\""),
            ("real", "int"),
            ("2/1", "3/1"),
            ("-13/17", "-13/18"),
            ("\"G\"", "\"L\""),
            ("\"a\"", "\"b\""),
            ("\"x\"", "\"z\""),
            ("[1,\"4/1\"]", "[0,\"4/1\"]"),
            ("[1,\"1/1\"]", "[2,\"1/1\"]"),
        ] {
            assert!(compare(REF, &LEAN.replace(from, to)).is_err(), "{from}");
        }
        assert!(compare(REF, &format!("{LEAN}\n")).is_err());
        for bad in ["0", "00", "-0", "0/5", "-1/0", "1/2/1", "1.0"] {
            assert!(compare(REF, &LEAN.replace("4/1", bad)).is_err());
        }
    }

    #[test]
    fn accepts_exact_equivalents_and_escaped_names() {
        let other = LEAN
            .replace("-1/2", "-02/4")
            .replace("0/1", "-0/3")
            .replace("2/1", "4/2")
            .replace(r#""a""#, r#""\u0061""#)
            .replace(r#""x""#, r#""\u0078""#)
            .replace("4/1", r#"\u0038/2"#)
            .replace(
                "-13/17",
                "-1300000000000000000000000/1700000000000000000000000",
            );
        assert_eq!(compare(REF, &other).unwrap(), (2, vec![1, 0]));
        assert!(compare(REF, &other.replace("-13000", "-13001")).is_err());
    }

    #[test]
    fn rejects_malformed_streams_even_when_both_match() {
        for malformed in [
            REF.replace("rift-linear", "unknown"),
            REF.replace("2,2]", "18446744073709551615,2]"),
            REF.replace(r#""z""#, r#""z\u0000""#),
            REF.replace(r#""b""#, r#""a""#),
            REF.replace(r#""G""#, r#""lt""#),
            REF.replace(r#"[0,"4"]"#, r#"[true,"4"]"#),
            REF.replace(r#"[0,"4"]"#, r#"[0,"0/2"]"#),
            REF.replace("-13/17", "-13/017"),
            REF.replace(r#""r","#, r#""q","#),
            REF.replace(r#""o","#, r#""other","#),
            REF.lines().take(5).collect::<Vec<_>>().join("\n"),
        ] {
            assert!(compare(&malformed, &malformed).is_err(), "{malformed}");
        }
    }
}
