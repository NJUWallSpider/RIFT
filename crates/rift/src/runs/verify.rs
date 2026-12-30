use super::record::Record;
use crate::{bootstrap, tui::Preferences};
use anyhow::{Context, Result, ensure};
use rift_core::{ArtifactId, ModelId, miplib::SolutionChecker};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

pub(crate) async fn verify(
    model: &Path,
    solution: Option<&Path>,
    run: Option<&str>,
    yes: bool,
    ui: Preferences,
) -> Result<u8> {
    let lang = ui.lang;
    let Some(selector) = run else {
        let path = solution.context("provide a solution path or --run ID")?;
        bootstrap::checker(yes, ui).await?;
        let mut file = regular(model)?;
        let id = ModelId(blake3::Hasher::new().update_reader(&mut file)?.finalize());
        return verify_solution(model, path, id);
    };
    let record = Record::open(selector, lang)?;
    let result = &record.result;
    let expected = result
        .solution_hash
        .context(lang.pick("no checked solution in this run", "此运行没有通过核验的解"))?;
    let source = record.solution()?;
    // Keep the bytes checked by MIPLIB identical to those hashed here, even
    // if the originals are replaced between validation and dependency setup.
    let temp = tempfile::tempdir()?;
    let input = temp
        .path()
        .join(if model.extension().is_some_and(|ext| ext == "gz") {
            "model.mps.gz"
        } else {
            "model.mps"
        });
    let candidate = temp.path().join("best.sol");
    let id = ModelId(copy_frozen(model, &input)?);
    ensure!(
        id == result.model_id,
        "model_id · {}",
        lang.pick(
            "use the original model bytes, including the exact gzip file",
            "请使用求解时的原始模型字节，压缩模型需用原 gzip 文件"
        )
    );
    ensure!(
        ArtifactId(copy_frozen(&source, &candidate)?) == expected,
        "solution_hash · {}",
        lang.pick("saved solution has changed", "保存的解文件已变化")
    );
    bootstrap::checker(yes, ui).await?;
    verify_solution(&input, &candidate, id)
}

fn regular(path: &Path) -> Result<File> {
    let metadata = path
        .metadata()
        .with_context(|| format!("open {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "expected a regular file at {}",
        path.display()
    );
    File::open(path).with_context(|| format!("open {}", path.display()))
}

fn copy_frozen(source: &Path, path: &Path) -> Result<blake3::Hash> {
    let mut reader = regular(source)?;
    let mut file = File::create_new(path)?;
    let mut buf = vec![0; 256 * 1024];
    let mut hash = blake3::Hasher::new();
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    Ok(hash.finalize())
}

fn verify_solution(model: &Path, path: &Path, model_id: ModelId) -> Result<u8> {
    let checker = SolutionChecker::new(model)?;
    match checker.check(path, || false) {
        Ok(checked) => {
            println!(
                "{}",
                serde_json::json!({
                    "accepted": true,
                    "model_id": model_id,
                    "trust": "miplib_verified",
                    "quality": checked.quality,
                })
            );
            Ok(0)
        }
        Err(diagnostic) => {
            println!(
                "{}",
                serde_json::json!({ "accepted": false, "diagnostic": diagnostic })
            );
            Ok(1)
        }
    }
}
