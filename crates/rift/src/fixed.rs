//! Direct, trusted MPS translation for the fixed base ablation only.
//! The generated module is the input to the proof, never a binding candidate.
use crate::{
    runtime::{
        process::capture_with,
        resources::{Resources, Role},
    },
    session,
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId,
    event::{BindingStatus, ModelBinding},
    miplib::SolutionChecker,
};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    time::Duration,
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const PREFIX: &str = include_str!("fixed/FixedBase.lean.in");
const SUFFIX: &str = include_str!("fixed/FixedModel.lean.in");

fn literal(out: &mut String, name: &str, data: &str) -> Result<()> {
    // Chunk only the source string literals. Every sparse term is stored inline.
    write!(out, "def {name} : String := String.join [")?;
    let mut rest = data;
    while !rest.is_empty() {
        let (part, tail) = rest.split_at(rest.floor_char_boundary(128 * 1024));
        out.push_str(&serde_json::to_string(part)?);
        if !tail.is_empty() {
            out.push_str(",\n");
        }
        rest = tail;
    }
    out.push_str("]\n");
    Ok(())
}
fn escape_name(name: &str) -> String {
    name.replace('%', "%25")
        .replace('|', "%7C")
        .replace(';', "%3B")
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
type Row = (
    String,
    String,
    Option<String>,
    Option<String>,
    Vec<(usize, String)>,
);
struct Translation {
    source: String,
    columns: usize,
    rows: usize,
    nnz: usize,
}
fn generate(stream: impl BufRead) -> Result<Translation> {
    translate(stream, crate::design::solver_only_lean())
}
fn translate(stream: impl BufRead, plain: bool) -> Result<Translation> {
    let (prefix, suffix) = if plain {
        (
            include_str!("fixed/PlainBase.lean.in"),
            include_str!("fixed/PlainModel.lean.in"),
        )
    } else {
        (PREFIX, SUFFIX)
    };
    let mut lines = stream.lines();
    let mut line = || -> Result<String> { Ok(lines.next().context("truncated original model")??) };
    let (tag, version, sense, offset, n, m): (String, u8, String, String, usize, usize) =
        serde_json::from_str(&line()?)?;
    ensure!(
        tag == "rift-sparse" && version == 1 && matches!(sense.as_str(), "min" | "max"),
        "expected sparse MPS records"
    );
    let mut out = format!(
        "{prefix}\ndef n := {n}\ndef m := {m}\ndef direction : Sense := .{sense}\ndef offset := {}\n",
        serde_json::to_string(&offset)?
    );
    let mut data = String::new();
    for i in 0..n {
        let (tag, name, kind, lo, hi): Column = serde_json::from_str(&line()?)?;
        ensure!(
            tag == "c" && !name.is_empty() && matches!(kind.as_str(), "int" | "real"),
            "invalid column"
        );
        if i > 0 {
            data.push(';');
        }
        write!(
            data,
            "{}|{kind}|{}|{}",
            escape_name(&name),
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
    let mut nnz = 0;
    for i in 0..m {
        let (tag, name, lo, hi, ts): Row = serde_json::from_str(&line()?)?;
        ensure!(tag == "r" && !name.is_empty(), "invalid row");
        if i > 0 {
            data.push(';');
        }
        write!(
            data,
            "{}|{}|{}|",
            escape_name(&name),
            lo.unwrap_or_default(),
            hi.unwrap_or_default()
        )?;
        nnz += ts.len();
        terms(&mut data, n, ts)?;
    }
    ensure!(lines.next().is_none(), "unexpected trailing records");
    writeln!(out, "def nnz := {nnz}")?;
    literal(&mut out, "rowData", &data)?;
    out.push_str(suffix);
    Ok(Translation {
        source: out,
        columns: n,
        rows: m,
        nnz,
    })
}

// Pin just the supplied object so the proof cannot substitute another base.
pub(crate) fn object_id(root: &Path) -> Result<ArtifactId> {
    for ext in ["private", "server"] {
        ensure!(
            !root.join(format!("BaseModel.olean.{ext}")).try_exists()?,
            "unexpected fixed module companion"
        );
    }
    let mut hash = blake3::Hasher::new();
    let mut f = File::open(root.join("BaseModel.olean"))?;
    ensure!(std::io::copy(&mut f, &mut hash)? > 0, "empty fixed module");
    Ok(ArtifactId(hash.finalize()))
}

pub async fn prepare(
    paths: &session::SessionPaths,
    mut lean: Command,
    stop: &CancellationToken,
    resources: &Resources,
    budget: Duration,
) -> Result<ModelBinding> {
    let original = paths.model();
    let published = paths.input.join("BaseModel.lean");
    let cancel = stop.clone();
    let (snapshot, detail) = tokio::task::spawn_blocking(move || -> Result<_> {
        let stream = SolutionChecker::new(&original)?.sparse_model(|| cancel.is_cancelled())?;
        let Translation {
            source,
            columns,
            rows,
            nnz,
        } = generate(BufReader::new(stream))?;
        session::atomic_write(&published, |f| f.write_all(source.as_bytes()))?;
        fs::set_permissions(&published, fs::Permissions::from_mode(0o444))?;
        Ok((
            ArtifactId::of(source.as_bytes()),
            format!("Direct MPS translation, {columns} columns, {rows} rows, {nnz} nonzeros"),
        ))
    })
    .await??;

    let staging = tempfile::tempdir_in(&paths.input)?;
    let output = staging.path().join("BaseModel.olean");
    lean.current_dir(&paths.input)
        .arg("-o")
        .arg(&output)
        .arg("BaseModel.lean");
    let (status, out, err) =
        capture_with(lean, budget, |cmd| resources.spawn(cmd, Role::Adaptive)).await?;
    ensure!(
        status.success(),
        "fixed input compilation failed: {out}{err}"
    );
    fs::set_permissions(&output, fs::Permissions::from_mode(0o444))?;
    let (staging, id) = tokio::task::spawn_blocking(move || -> Result<_> {
        let id = object_id(staging.path())?;
        Ok((staging, id))
    })
    .await??;
    fs::rename(
        staging.path().join("BaseModel.olean"),
        paths.input.join("BaseModel.olean"),
    )?;

    // Reuse the controller's input slot and proof protocol without claiming a
    // successful MPS comparison. The source snapshot lives in input/.
    Ok(ModelBinding {
        revision: 1,
        module: "BaseModel".into(),
        declaration: "baseModel".into(),
        snapshot,
        base_model_hash: Some(id),
        status: BindingStatus::Translated,
        detail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXAMPLE: &str = r#"["rift-sparse",1,"max","-1/2",2,3]
["c","X","int","0","3"]
["c","Y","real",null,null]
["o",[[0,"1"],[1,"2"]]]
["r","D","3",null,[[0,"1"],[1,"1"]]]
["r","E","2/3","5/7",[[1,"1/7"],[1,"-1/7"]]]
["r","L",null,"4",[]]
"#;
    #[test]
    fn fixed_records_are_deterministic() -> Result<()> {
        let t = generate(EXAMPLE.as_bytes())?;
        assert_eq!((t.columns, t.rows, t.nnz), (2, 3, 4));
        assert_eq!(t.source, generate(EXAMPLE.as_bytes())?.source);
        assert!(t.source.contains("X|int|0|3;Y|real||"));
        assert!(
            t.source
                .contains("D|3||0,1 1,1;E|2/3|5/7|1,1/7 1,-1/7;L||4|")
        );
        assert!(t.source.contains("direction : Sense := .max"));
        assert!(generate(EXAMPLE.replace("[0,", "[2,").as_bytes()).is_err());
        assert!(
            generate(EXAMPLE.replace("D", "D;|%").as_bytes())?
                .source
                .contains("D%3B%7C%25")
        );
        Ok(())
    }
    #[test]
    fn plain_input_has_identical_records_without_rift() -> Result<()> {
        let plain = translate(EXAMPLE.as_bytes(), true)?;
        let normal = translate(EXAMPLE.as_bytes(), false)?;
        assert!(!plain.source.contains("RIFT"));
        for field in [
            "def n ",
            "def m ",
            "def colData ",
            "def costData ",
            "def rowData ",
            "def nnz ",
            "def direction ",
            "def offset ",
        ] {
            let value = |s: &str| s.lines().find(|l| l.starts_with(field)).unwrap().to_owned();
            assert_eq!(value(&plain.source), value(&normal.source));
        }
        Ok(())
    }
    #[test]
    fn supplied_object_is_pinned() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("BaseModel.olean");
        fs::write(&file, b"input")?;
        let expected = object_id(tmp.path())?;
        fs::write(&file, b"other")?;
        assert_ne!(expected, object_id(tmp.path())?);
        fs::write(file.with_extension("olean.private"), b"unrequested")?;
        assert!(object_id(tmp.path()).is_err());
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires RIFT_FIXED_TEST_MODEL, RIFT_FIXED_TEST_OUTPUT, LEAN_PATH and lean"]
    async fn emit_fixed_model() -> Result<()> {
        crate::design::init()?;
        let input = std::env::var("RIFT_FIXED_TEST_MODEL")?;
        let dst = std::env::var("RIFT_FIXED_TEST_OUTPUT")?;
        let id = rift_core::SessionId(uuid::Uuid::new_v4());
        let paths = session::SessionPaths::create(Path::new(&dst), id, input.ends_with(".gz"))?;
        fs::copy(input, paths.model())?;
        let budget = Duration::from_secs(3600);
        let resources = Resources::prepare(
            id,
            crate::config::ResourceBudget {
                time_limit: budget,
                baseline_threads: 2,
                adaptive_threads: 6,
                memory_limit_mib: None,
            },
        )?;
        let mut lean = Command::new("lean");
        lean.args(["-s", "131072", "-j2"]);
        let fixed = prepare(&paths, lean, &CancellationToken::new(), &resources, budget).await?;
        assert_eq!(fixed.status, BindingStatus::Translated);
        assert_eq!(
            ModelBinding::for_proof(Some(&fixed))
                .unwrap()
                .base_model_hash,
            Some(object_id(&paths.input)?)
        );
        assert_eq!(fs::read_dir(&paths.bindings)?.count(), 0);
        println!("{}  {}", fixed.detail, paths.input.display());
        Ok(())
    }
}
