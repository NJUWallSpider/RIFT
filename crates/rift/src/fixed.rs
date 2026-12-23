//! Deterministic base for the direct structural binding ablation.
//! This converter is not a new source of evidence. Every generated definition
//! still goes through the normal exact binding, identity check and Replay.
use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    session,
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    event::{BindingStatus, ModelBinding},
    protocol::MAX_MODEL_SOURCE,
};
use std::{
    fmt::Write as _,
    fs::File,
    io::{BufRead, BufReader, Write},
};

const PREFIX: &str = include_str!("fixed/FixedBase.lean.in");
const SUFFIX: &str = include_str!("fixed/FixedModel.lean.in");

fn literal(out: &mut String, name: &str, data: &str) -> Result<()> {
    // Keep each literal small enough for native compilation and the C exporter.
    ensure!(data.is_ascii(), "expected ASCII sparse data");
    write!(out, "def {name} : String := String.join [")?;
    for (i, part) in data.as_bytes().chunks(128 * 1024).enumerate() {
        if i > 0 {
            out.push_str(",\n");
        }
        out.push_str(&serde_json::to_string(std::str::from_utf8(part)?)?);
    }
    out.push_str("]\n");
    Ok(())
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:.-".contains(&b))
}
fn terms(out: &mut String, n: usize, ts: Vec<(usize, String)>) -> Result<()> {
    for (i, (v, k)) in ts.into_iter().enumerate() {
        ensure!(v < n, "invalid variable index");
        if i > 0 {
            out.push(' ');
        }
        write!(out, "{v},{k}")?;
    }
    Ok(())
}
type Column = (String, String, String, Option<String>, Option<String>);
type Row = (String, String, String, String, Vec<(usize, String)>);
fn generate(stream: impl BufRead) -> Result<String> {
    let mut lines = stream.lines();
    let mut line = || -> Result<String> { Ok(lines.next().context("truncated original model")??) };
    let (tag, version, sense, offset, n, m): (String, u8, String, String, usize, usize) =
        serde_json::from_str(&line()?)?;
    ensure!(
        tag == "rift-linear" && version == 1 && matches!(sense.as_str(), "min" | "max"),
        "expected a linear model"
    );
    let mut out = format!(
        "{PREFIX}\ndef n := {n}\ndef m := {m}\ndef direction : Sense := .{sense}\ndef offset := {}\n",
        serde_json::to_string(&offset)?
    );
    let mut data = String::new();
    for i in 0..n {
        let (tag, name, kind, lo, hi): Column = serde_json::from_str(&line()?)?;
        ensure!(
            tag == "c" && valid_name(&name) && matches!(kind.as_str(), "int" | "real"),
            "invalid column"
        );
        if i > 0 {
            data.push(';');
        }
        write!(
            data,
            "{name}|{kind}|{}|{}",
            lo.unwrap_or_default(),
            hi.unwrap_or_default()
        )?;
    }
    literal(&mut out, "colData", &data)?;
    data.clear();
    let (tag, costs): (String, Vec<(usize, String)>) = serde_json::from_str(&line()?)?;
    ensure!(tag == "o", "missing objective");
    terms(&mut data, n, costs)?;
    literal(&mut out, "costData", &data)?;
    data.clear();
    for i in 0..m {
        let (tag, name, rel, rhs, ts): Row = serde_json::from_str(&line()?)?;
        ensure!(
            tag == "r" && valid_name(&name) && matches!(rel.as_str(), "E" | "L" | "G"),
            "invalid row"
        );
        if i > 0 {
            data.push(';');
        }
        write!(data, "{name}|{rel}|{rhs}|")?;
        terms(&mut data, n, ts)?;
    }
    ensure!(lines.next().is_none(), "unexpected trailing records");
    literal(&mut out, "rowData", &data)?;
    out.push_str(SUFFIX);
    Ok(out)
}

pub async fn prepare(paths: &session::SessionPaths, store: &ArtifactStore) -> Result<ModelBinding> {
    let original = paths.bindings.join("original.jsonl");
    let published = paths.input.join("BaseModel.lean");
    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let source = generate(BufReader::new(File::open(original)?))?;
        let mut archive = serde_json::to_vec(&("BaseModel", &source))?;
        archive.push(b'\n');
        ensure!(
            archive.len() as u64 <= MAX_MODEL_SOURCE,
            "fixed model exceeds submission limit"
        );
        session::atomic_write(&published, |f| f.write_all(source.as_bytes()))?;
        Ok(archive)
    })
    .await??;
    let snapshot = store
        .receive(
            ArtifactKind::ModelSource,
            bytes.len() as u64,
            &mut bytes.as_slice(),
        )
        .await?;
    Ok(ModelBinding {
        revision: 1,
        module: "BaseModel".into(),
        declaration: "baseModel".into(),
        snapshot,
        base_model_hash: None,
        status: BindingStatus::Checking,
        detail: "checking fixed sparse base".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXAMPLE: &str = r#"["rift-linear",1,"max","-1/2",2,3]
["c","X","int","0","3"]
["c","Y","real",null,null]
["o",[[0,"1"],[1,"2"]]]
["r","D","G","3",[[0,"1"],[1,"1"]]]
["r","E","E","2/3",[[1,"1/7"]]]
["r","L","L","4",[]]
"#;
    #[test]
    fn fixed_records_are_deterministic() -> Result<()> {
        let source = generate(EXAMPLE.as_bytes())?;
        assert_eq!(source, generate(EXAMPLE.as_bytes())?);
        assert!(source.contains("X|int|0|3;Y|real||"));
        assert!(source.contains("D|G|3|0,1 1,1;E|E|2/3|1,1/7;L|L|4|"));
        assert!(source.contains("direction : Sense := .max"));
        assert!(generate(EXAMPLE.replace("[0,", "[2,").as_bytes()).is_err());
        assert!(generate(EXAMPLE.replace("D", "D;").as_bytes()).is_err());
        Ok(())
    }
    #[test]
    #[ignore = "uses a supplied original-model file for Lean integration tests"]
    fn emit_fixed_model() -> Result<()> {
        let path = std::env::var("RIFT_FIXED_TEST_MODEL")?;
        let source = generate(BufReader::new(File::open(path)?))?;
        std::fs::write(std::env::var("RIFT_FIXED_TEST_OUTPUT")?, source)?;
        Ok(())
    }
}
