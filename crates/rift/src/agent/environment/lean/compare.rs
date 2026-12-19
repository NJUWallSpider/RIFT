//! Exact fast path for the two canonical linear streams. Every miss (including
//! escaped names and equivalent noncanonical fractions) goes to bind.py, which
//! compares arbitrary rationals and explains the first discrepancy to the agent.
use serde::Deserialize;
use std::{collections::HashMap, fs, path::Path, str::Lines};

fn next<'a, T: Deserialize<'a>>(lines: &mut Lines<'a>) -> Option<T> {
    serde_json::from_str(lines.next()?).ok()
}

fn name_ok(s: &str) -> bool {
    !s.is_empty() && !s.bytes().any(|b| b.is_ascii_control())
}

// Compare only identical numerator/denominator digits. No rounding, bounded
// integer conversion, hashing of coefficients, or cross-multiplication.
fn rational(s: &str) -> Option<&str> {
    let (num, den) = s.split_once('/').unwrap_or((s, "1"));
    let digits = num.strip_prefix('-').unwrap_or(num);
    if digits.is_empty()
        || (digits.starts_with('0') && num != "0")
        || den.is_empty()
        || den.starts_with('0')
        || !digits
            .bytes()
            .chain(den.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(if den == "1" { num } else { s })
}

type Terms<'a> = Vec<(usize, &'a str)>;

fn normalize<'a>(mut terms: Terms<'a>, order: &[usize]) -> Option<Terms<'a>> {
    for (i, q) in &mut terms {
        *i = *order.get(*i)?;
        *q = rational(q)?;
        if q.starts_with('0') {
            return None;
        }
    }
    terms.sort_unstable_by_key(|t| t.0);
    if terms.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return None;
    }
    Some(terms)
}

type Header<'a> = (&'a str, u8, &'a str, &'a str, usize, usize);
type Column<'a> = (&'a str, &'a str, &'a str, Option<&'a str>, Option<&'a str>);
type Row<'a> = (&'a str, &'a str, &'a str, &'a str, Terms<'a>);

fn compare(original: &str, expanded: &str) -> Option<(usize, Vec<usize>)> {
    let mut a = original.lines();
    let mut b = expanded.lines();
    let ("rift-linear", 1, sense @ ("min" | "max"), offset, n, m) = next::<Header>(&mut a)? else {
        return None;
    };
    let ("rift-linear", 1, s, k, cols, rows) = next::<Header>(&mut b)? else {
        return None;
    };
    if (sense, rational(offset)?, n, m) != (s, rational(k)?, cols, rows) {
        return None;
    }

    fn column((tag, key, kind, lo, hi): Column<'_>) -> Option<(&str, (&str, &str, &str))> {
        if tag != "c" || !name_ok(key) || !matches!(kind, "int" | "real") {
            return None;
        }
        Some((
            key,
            (
                kind,
                lo.map_or(Some(""), rational)?,
                hi.map_or(Some(""), rational)?,
            ),
        ))
    }
    let mut columns = HashMap::new();
    for i in 0..n {
        let (key, spec) = column(next(&mut a)?)?;
        if columns.insert(key, (i, spec)).is_some() {
            return None;
        }
    }
    let mut order = Vec::with_capacity(n);
    for _ in 0..n {
        let (key, spec) = column(next(&mut b)?)?;
        let (i, old) = columns.remove(key)?;
        if old != spec {
            return None;
        }
        order.push(i);
    }
    let ids = (0..n).collect::<Vec<_>>();
    let ("o", obj) = next::<(&str, Terms)>(&mut a)? else {
        return None;
    };
    let ("o", other) = next::<(&str, Terms)>(&mut b)? else {
        return None;
    };
    if normalize(obj, &ids)? != normalize(other, &order)? {
        return None;
    }

    let mut expected = HashMap::new();
    for _ in 0..m {
        let ("r", key, op @ ("L" | "G" | "E"), rhs, terms) = next::<Row>(&mut a)? else {
            return None;
        };
        let row = (op, rational(rhs)?, normalize(terms, &ids)?);
        if !name_ok(key) || expected.insert(key, row).is_some() {
            return None;
        }
    }
    for _ in 0..m {
        let ("r", key, op, rhs, terms) = next::<Row>(&mut b)? else {
            return None;
        };
        if expected.remove(key)? != (op, rational(rhs)?, normalize(terms, &order)?) {
            return None;
        }
    }
    (a.next().is_none() && b.next().is_none()).then_some((m, order))
}

pub(super) fn match_files(original: &Path, expanded: &Path) -> Option<serde_json::Value> {
    // Keep the streaming fallback for very large files.
    let read = |path: &Path| {
        if path.metadata().ok()?.len() > 128 * 1024 * 1024 {
            return None;
        }
        fs::read_to_string(path).ok()
    };
    let (rows, order) = compare(&read(original)?, &read(expanded)?)?;
    Some(serde_json::json!({"columns":order.len(), "rows":rows, "variable_map":order}))
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn matches_permutations_and_defers_every_discrepancy() {
        assert_eq!(compare(REF, LEAN), Some((2, vec![1, 0])));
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
            assert!(compare(REF, &LEAN.replace(from, to)).is_none(), "{from}");
        }
        assert!(compare(REF, &format!("{LEAN}\n")).is_none());
        for bad in ["0", "00", "-0", "0/5", "-1/0", "1/2/1", "1.0"] {
            assert!(normalize(vec![(0, bad)], &[0]).is_none());
        }
    }
}
