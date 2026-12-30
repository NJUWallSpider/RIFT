//! Only read the two published metadata files. Never reconstruct results
//! from historical events with the current controller.
use crate::{config::data_dir, session::Manifest, tui::Lang};
use anyhow::{Context, Result, bail, ensure};
use rift_core::{SessionId, claim::TrustLevel, result::SolveResult, state::LaneStatus};
use std::{
    fs::{self, File, TryLockError},
    io::{self, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) const BEST: &str = "artifacts/solutions/best.sol";
// Keep corrupt directories and large agent logs out of the listing path.
const MAX_METADATA: u64 = 16 * 1024 * 1024;

pub(super) struct Record {
    pub root: PathBuf,
    pub result: SolveResult,
    pub manifest: Option<Manifest>,
    pub bytes: Vec<u8>,
}

pub(super) fn directories() -> Result<Vec<(SessionId, PathBuf)>> {
    let parent = data_dir()?.join("runs");
    let entries = match fs::read_dir(&parent) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err).with_context(|| format!("list {}", parent.display())),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|s| Uuid::parse_str(s).ok()) else {
            continue;
        };
        if entry.file_type()?.is_dir() && id.to_string() == name.to_string_lossy() {
            found.push((SessionId(id), entry.path()));
        }
    }
    Ok(found)
}

fn resolve(selector: &str, lang: Lang) -> Result<PathBuf> {
    let path = Path::new(selector);
    if path.is_absolute() || selector.contains('/') {
        ensure!(
            path.is_dir(),
            "{} {selector}",
            lang.pick("No run directory", "找不到运行目录")
        );
        return Ok(path.canonicalize()?);
    }
    let key = selector.to_ascii_lowercase();
    ensure!(
        (4..=36).contains(&key.len())
            && key
                .bytes()
                .enumerate()
                .all(|(i, ch)| if matches!(i, 8 | 13 | 18 | 23) {
                    ch == b'-'
                } else {
                    ch.is_ascii_hexdigit()
                }),
        "{}",
        lang.pick(
            "Expected a run ID, prefix of 4 or more characters, or directory path",
            "请指定运行 ID、至少 4 位的前缀或目录路径"
        )
    );
    let mut matches = directories()?
        .into_iter()
        .filter(|(id, _)| id.to_string().starts_with(&key));
    let (_, root) = matches.next().with_context(|| {
        format!(
            "{} {selector}",
            lang.pick("No run with ID", "找不到运行 ID")
        )
    })?;
    ensure!(
        matches.next().is_none(),
        "{} {selector}",
        lang.pick(
            "ambiguous run ID, use more characters or the full UUID",
            "运行 ID 不唯一，请使用更长的前缀或完整 UUID"
        )
    );
    Ok(root.canonicalize()?)
}

pub(super) fn active(root: &Path) -> Result<bool> {
    let path = root.join("run.lock");
    if !path.try_exists()? {
        return Ok(false);
    }
    ensure!(path.symlink_metadata()?.is_file(), "invalid run.lock");
    let file = File::open(path)?;
    match file.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(err)) => Err(err.into()),
    }
}

fn metadata(path: &Path) -> Result<Option<Vec<u8>>> {
    let info = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        info.is_file() && info.len() <= MAX_METADATA,
        "invalid metadata file {}",
        path.display()
    );
    let mut bytes = Vec::with_capacity(info.len() as usize);
    File::open(path)?
        .take(MAX_METADATA + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_METADATA, "metadata too large");
    Ok(Some(bytes))
}

fn version(bytes: &[u8]) -> Result<u32> {
    #[derive(serde::Deserialize)]
    struct Header {
        schema_version: u32,
    }
    let v = serde_json::from_slice::<Header>(bytes)?.schema_version;
    ensure!(
        matches!(
            v,
            rift_core::SCHEMA_VERSION | rift_core::result::ADAPTIVE_ONLY_VERSION
        ),
        "unsupported schema_version {v}"
    );
    Ok(v)
}

pub(super) fn manifest(root: &Path, id: Option<SessionId>) -> Result<Option<Manifest>> {
    let Some(bytes) = metadata(&root.join("manifest.json"))? else {
        return Ok(None);
    };
    version(&bytes)?;
    let manifest: Manifest = serde_json::from_slice(&bytes).context("invalid manifest.json")?;
    ensure!(
        id.is_none_or(|expected| expected == manifest.session_id),
        "manifest session_id mismatch"
    );
    Ok(Some(manifest))
}

pub(super) fn committed(
    root: &Path,
    id: Option<SessionId>,
    manifest: Option<&Manifest>,
) -> Result<Option<(SolveResult, Vec<u8>)>> {
    let Some(bytes) = metadata(&root.join("result.json"))? else {
        return Ok(None);
    };
    version(&bytes)?;
    let r: SolveResult = serde_json::from_slice(&bytes).context("invalid result.json")?;
    ensure!(
        id.is_none_or(|expected| expected == r.session_id),
        "result session_id mismatch"
    );
    validate(&r, manifest)?;
    Ok(Some((r, bytes)))
}

fn validate(r: &SolveResult, m: Option<&Manifest>) -> Result<()> {
    let disabled = r.baseline.status == LaneStatus::Disabled;
    ensure!(
        r.schema_version == rift_core::result::schema_version(disabled),
        "schema_version inconsistent with baseline.status"
    );
    ensure!(
        r.status == r.termination.reason,
        "status differs from termination.reason"
    );
    if let Some(m) = m {
        ensure!(r.session_id == m.session_id, "manifest session_id mismatch");
        ensure!(
            r.model_id == m.controller.model_id,
            "manifest model_id mismatch"
        );
        ensure!(
            r.objective_sense == m.controller.objective_sense
                && r.no_verify == m.controller.no_verify
                && disabled == m.controller.no_baseline
                && disabled == m.baseline.is_none()
                && r.schema_version == m.schema_version,
            "result and manifest settings disagree"
        );
    }
    match r.solution_artifact.as_deref() {
        Some(BEST) => ensure!(
            r.solution_hash.is_some()
                && r.primal_trust == Some(TrustLevel::MiplibVerified)
                && r.primal_bound.is_some(),
            "invalid solution_hash or primal evidence"
        ),
        None => ensure!(
            r.solution_hash.is_none() && r.primal_bound.is_none(),
            "missing solution_artifact"
        ),
        Some(_) => bail!("unexpected solution_artifact path"),
    }
    Ok(())
}

impl Record {
    pub fn open(selector: &str, lang: Lang) -> Result<Self> {
        let root = resolve(selector, lang)?;
        let id = root
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .map(SessionId);
        let manifest = manifest(&root, id)?;
        let Some((result, bytes)) = committed(&root, id, manifest.as_ref())? else {
            let message = if active(&root)? {
                lang.pick("run still in progress", "运行尚未结束")
            } else {
                lang.pick(
                    "incomplete run, no result.json",
                    "运行记录不完整，未找到 result.json",
                )
            };
            bail!("{message} · {}", root.display());
        };
        Ok(Self {
            root,
            result,
            manifest,
            bytes,
        })
    }

    pub fn solution(&self) -> Result<PathBuf> {
        let path = self.root.join(BEST);
        ensure!(
            path.symlink_metadata()
                .with_context(|| format!("read {}", path.display()))?
                .is_file()
                && path.canonicalize()? == path,
            "unexpected solution_artifact file"
        );
        Ok(path)
    }
}
