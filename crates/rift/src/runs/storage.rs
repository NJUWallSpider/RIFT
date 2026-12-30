use crate::{
    cli::{ReadFormat, ReadOptions},
    config::data_dir,
    tui::Preferences,
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Serialize)]
struct Group {
    id: &'static str,
    roots: Vec<PathBuf>,
    files: u64,
    bytes: u64,
    skipped: u64,
}

fn measure(id: &'static str, roots: Vec<PathBuf>, seen: &mut HashSet<(u64, u64)>) -> Group {
    let mut stack = roots.clone();
    let mut group = Group {
        id,
        roots,
        files: 0,
        bytes: 0,
        skipped: 0,
    };
    while let Some(item) = stack.pop() {
        let meta = match item.symlink_metadata() {
            Ok(info) => info,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                group.skipped += 1;
                continue;
            }
        };
        if meta.is_symlink() {
            group.skipped += 1;
            continue;
        }
        if meta.is_file() && (meta.nlink() <= 1 || seen.insert((meta.dev(), meta.ino()))) {
            group.bytes = group.bytes.saturating_add(meta.len());
            group.files += 1;
        } else if meta.is_dir() {
            if !seen.insert((meta.dev(), meta.ino())) {
                continue;
            }
            let Ok(entries) = fs::read_dir(item) else {
                group.skipped += 1;
                continue;
            };
            for entry in entries {
                match entry {
                    Ok(e) => stack.push(e.path()),
                    Err(_) => group.skipped += 1,
                }
            }
        }
    }
    group
}

pub(crate) fn storage(source: Option<&Path>, display: ReadOptions) -> Result<u8> {
    let lang = Preferences::load(display.language).lang;
    let data = data_dir()?;
    let mut seen = HashSet::new();
    let mut groups = vec![
        (
            lang.pick("Downloads and tools", "下载与工具"),
            measure(
                "downloads",
                ["dependencies", "lean", "tools"]
                    .map(|s| data.join(s))
                    .to_vec(),
                &mut seen,
            ),
        ),
        (
            lang.pick("Run evidence", "运行证据"),
            measure("runs", vec![data.join("runs")], &mut seen),
        ),
    ];
    if let Some(source) = source {
        let src = source.canonicalize()?;
        ensure!(
            src.join("Cargo.toml").is_file() && src.join("crates/rift").is_dir(),
            "--source expects a RIFT checkout"
        );
        groups.push((
            lang.pick("Build cache", "构建缓存"),
            measure(
                "build",
                ["target", "lean/.lake", "dist"]
                    .map(|p| src.join(p))
                    .to_vec(),
                &mut seen,
            ),
        ));
        groups.push((
            lang.pick("Research", "研究资料"),
            measure("research", vec![src.join("reports")], &mut seen),
        ));
    }
    crate::tui::write_report(|out| {
        if display.format == ReadFormat::Json {
            writeln!(
                out,
                "{}",
                serde_json::json!({"schema_version":1,"groups":groups.iter().map(|(_,group)|group).collect::<Vec<_>>()})
            )?;
        } else {
            writeln!(
                out,
                "{}",
                lang.pick(
                    "Logical file sizes · read only, links and inaccessible paths skipped",
                    "文件逻辑大小 · 只读，跳过软链接和不可访问项"
                )
            )?;
            for (label, group) in groups {
                writeln!(
                    out,
                    "{label} · {:.2} MiB · {} {} · {} {}",
                    group.bytes as f64 / 1_048_576.,
                    group.files,
                    lang.pick("files", "个文件"),
                    lang.pick("skipped", "跳过"),
                    group.skipped
                )?;
                for dir in group.roots {
                    writeln!(out, "  {}", dir.display())?;
                }
            }
        }
        Ok(())
    })?;
    Ok(0)
}
