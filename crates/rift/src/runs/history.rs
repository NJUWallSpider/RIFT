use super::record::{self, Record};
use crate::{
    cli::{ReadFormat, RunsCommand},
    tui::{self, Lang, Preferences},
};
use anyhow::Result;
use rift_core::{SessionId, claim::TrustLevel, state::TerminationReason};
use serde::Serialize;
use std::{fs, io::Write, path::Path, time::UNIX_EPOCH};

#[derive(Serialize)]
struct Row {
    session_id: SessionId,
    timestamp_ms: Option<u64>,
    timestamp_source: &'static str,
    state: &'static str,
    model_name: Option<String>,
    status: Option<TerminationReason>,
    primal_bound: Option<f64>,
    trust: Option<TrustLevel>,
    diagnostic: Option<String>,
}

fn modified(path: &Path) -> Option<u64> {
    Some(
        fs::symlink_metadata(path)
            .ok()?
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis() as u64,
    )
}

fn date(ms: Option<u64>) -> String {
    let Some(t) = ms.and_then(|ms| {
        time::OffsetDateTime::from_unix_timestamp_nanos(ms as i128 * 1_000_000).ok()
    }) else {
        return "—".into();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

// Never let a filename, model name or recorded diagnostic rewrite a row.
fn single_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

impl Row {
    fn new(session_id: SessionId, root: &Path) -> Self {
        let mtime = modified(&root.join("result.json"));
        let mut row = Self {
            session_id,
            timestamp_ms: mtime.or_else(|| modified(root)),
            timestamp_source: if mtime.is_some() {
                "result_mtime"
            } else {
                "directory_mtime"
            },
            state: "unreadable",
            model_name: None,
            status: None,
            primal_bound: None,
            trust: None,
            diagnostic: None,
        };
        if let Err(err) = row.load(root) {
            row.diagnostic = Some(format!("{err:#}"));
        }
        row
    }

    fn load(&mut self, root: &Path) -> Result<()> {
        let id = Some(self.session_id);
        let manifest = record::manifest(root, id)?;
        if let Some(m) = &manifest {
            self.model_name = m.model_name.clone();
            if let Some(t) = m.started_at_unix_ms {
                self.timestamp_ms = Some(t);
                self.timestamp_source = "started";
            }
        }
        if let Some((r, _)) = record::committed(root, id, manifest.as_ref())? {
            self.state = "finished";
            self.status = Some(r.status);
            self.trust = r.termination.trust;
            self.primal_bound = r.primal_bound.map(|p| p.get());
        } else {
            self.state = if record::active(root)? {
                "running"
            } else {
                "incomplete"
            };
        }
        Ok(())
    }

    fn print(&self, out: &mut dyn Write, lang: Lang, len: usize) -> Result<()> {
        let source = match self.timestamp_source {
            "started" => lang.pick("start", "开始"),
            "result_mtime" => lang.pick("result mtime", "结果修改"),
            _ => lang.pick("dir mtime", "目录修改"),
        };
        let state = match self.state {
            "running" => lang.pick("running", "运行中"),
            "incomplete" => lang.pick("incomplete", "记录不完整"),
            "unreadable" => lang.pick("unreadable", "无法读取"),
            _ => self.status.map_or("—", |s| lang.reason(s)),
        };
        let name = single_line(self.model_name.as_deref().unwrap_or("—"));
        let trust = match self.trust {
            Some(TrustLevel::AgentReported) => {
                lang.pick("Unverified Agent report", "Agent 未证报告")
            }
            Some(t) => lang.trust(t),
            None => "—",
        };
        let primal = self
            .primal_bound
            .map_or_else(|| "—".into(), |p| p.to_string());
        writeln!(
            out,
            "{} {source}  {}  {name}  {state}  {primal}  {trust}",
            date(self.timestamp_ms),
            &self.session_id.to_string()[..len]
        )?;
        if let Some(note) = &self.diagnostic {
            writeln!(out, "  {}", single_line(note))?;
        }
        Ok(())
    }
}

fn list(out: &mut dyn Write, limit: usize, format: ReadFormat, lang: Lang) -> Result<()> {
    let mut rows: Vec<_> = record::directories()?
        .into_iter()
        .map(|(id, root)| Row::new(id, &root))
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.timestamp_ms));
    if format == ReadFormat::Json {
        rows.truncate(limit);
        writeln!(
            out,
            "{}",
            serde_json::json!({"schema_version":1,"runs":rows})
        )?;
    } else if rows.is_empty() {
        writeln!(
            out,
            "{}",
            lang.pick(
                "No runs yet. Try rift start --plan.",
                "暂无运行记录。可用 rift start --plan 预览。"
            )
        )?;
    } else {
        writeln!(
            out,
            "{}",
            lang.pick(
                "UTC time and source     ID  Model  Status  Primal  Decision",
                "UTC 时间和来源           ID  模型  状态  最佳解  判停依据"
            )
        )?;
        // A displayed prefix must stay unique even outside the requested page.
        let mut ids: Vec<_> = rows.iter().map(|r| r.session_id.to_string()).collect();
        ids.sort_unstable();
        let len = ids
            .windows(2)
            .map(|pair| {
                pair[0]
                    .bytes()
                    .zip(pair[1].bytes())
                    .take_while(|(a, b)| a == b)
                    .count()
                    + 1
            })
            .max()
            .unwrap_or(8)
            .max(8);
        for row in rows.iter().take(limit) {
            row.print(out, lang, len)?;
        }
        writeln!(
            out,
            "rift runs show <ID>  ·  rift verify <MODEL> --run <ID>"
        )?;
    }
    Ok(())
}

fn show(out: &mut dyn Write, id: &str, format: ReadFormat, lang: Lang) -> Result<()> {
    let record = Record::open(id, lang)?;
    if format == ReadFormat::Json {
        out.write_all(&record.bytes)?;
        return Ok(());
    }
    let t = |en, zh| lang.pick(en, zh);
    let root = &record.root;
    let r = &record.result;
    writeln!(
        out,
        "{} {} · v{} · {}",
        t("Run", "运行"),
        r.session_id,
        r.schema_version,
        t(
            "Saved evidence only. No new solver, agent or Lean check.",
            "仅展示当时保存的证据，未重新执行求解器、Agent 或 Lean。"
        )
    )?;
    if let Some(m) = &record.manifest {
        let name = single_line(m.model_name.as_deref().unwrap_or("—"));
        let start = m
            .started_at_unix_ms
            .map(|ms| format!(" · {} UTC", date(Some(ms))))
            .unwrap_or_default();
        writeln!(
            out,
            "{} {name} · RIFT {}{start}",
            t("Model", "模型"),
            m.rift_version
        )?;
        writeln!(
            out,
            "{} {} s · {} {} · {} {}/{} (Baseline/Adaptive)",
            t("Budget", "预算"),
            m.controller.time_limit_ms as f64 / 1000.,
            t("target", "目标间隙"),
            tui::percent(m.controller.relative_gap_limit.get()),
            t("threads", "线程"),
            m.resources.baseline_threads.unwrap_or(m.resources.threads),
            m.resources.adaptive_threads.unwrap_or(m.resources.threads)
        )?;
        if let Some(b) = &m.baseline {
            writeln!(out, "Baseline · {} {}", b.name, b.version)?;
        }
        if let Some(a) = &m.adaptive {
            writeln!(
                out,
                "Adaptive · {} · {} · {} · {}",
                a.model.as_deref().unwrap_or("—"),
                a.effort,
                a.backend_policy,
                a.network_policy
            )?;
        }
        if let Some(o) = &m.observer {
            writeln!(out, "Observer · {}", o.model.as_deref().unwrap_or("—"))?;
        }
    } else {
        writeln!(
            out,
            "{}",
            t(
                "Missing manifest.json. Settings unknown.",
                "未找到 manifest.json，配置未知。"
            )
        )?;
    }
    tui::write_outcome(&mut *out, r, root, lang)?;
    writeln!(out, "model_id · {}", r.model_id)?;
    if let Some(hash) = r.solution_hash {
        writeln!(out, "solution_hash · {hash}")?;
        if let Err(err) = record.solution() {
            writeln!(
                out,
                "{} · {err:#}",
                t("Solution unavailable", "解文件不可用")
            )?;
        }
    }
    if let Some(b) = &r.binding {
        writeln!(
            out,
            "{} #{} · {} · {}.{} · {}",
            t("Binding", "绑定"),
            b.revision,
            lang.binding(b.status),
            b.module,
            b.declaration,
            b.snapshot
        )?;
        if let Some(id) = b.base_model_hash {
            writeln!(out, "base_model_hash · {id}")?;
        }
    }
    if let Some(goal) = &r.proof.goal {
        use rift_core::{bounds::ObjectiveSense, proof::GoalKind};
        let kind = match (goal.kind, r.objective_sense) {
            (GoalKind::Infeasible, _) => t("infeasibility", "不可行"),
            (GoalKind::Unbounded, _) => t("unboundedness", "无界"),
            (GoalKind::LowerBound, ObjectiveSense::Minimize) => t("lower bound", "下界"),
            (GoalKind::LowerBound, ObjectiveSense::Maximize) => t("upper bound", "上界"),
        };
        writeln!(
            out,
            "{} G{} · {} · {}.{} · {}",
            t("Goal", "目标"),
            goal.goal_id,
            kind,
            goal.module,
            goal.theorem,
            lang.proof(r.proof.status, r.proof_finished_ms.is_some())
        )?;
        if let Some(target) = &goal.target {
            writeln!(
                out,
                "{} · {target}",
                t(
                    "Exact target (minimization units)",
                    "精确阈值（最小化单位）"
                )
            )?;
        }
    }
    if let Some(reason) = &r.proof.last_error {
        writeln!(
            out,
            "{} · {}",
            t("Last proof diagnostic", "最近的证明诊断"),
            single_line(reason)
        )?;
    }
    if let Some(replay) = &r.proof.replay {
        writeln!(
            out,
            "{} {} · {} {} · {} {}",
            t("Dependencies", "依赖"),
            replay.dependencies.len(),
            t("Native axioms", "原生计算公理"),
            replay.native_axiom_count,
            t("Solver premises", "求解器前提"),
            replay.solver_premise_count
        )?;
    }
    if !r.termination.supporting_claims.is_empty() {
        writeln!(
            out,
            "{} · {}",
            t("Supporting claim IDs", "支持终止的声明 ID"),
            r.termination
                .supporting_claims
                .iter()
                .map(|id| id.0.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )?;
    }
    writeln!(
        out,
        "Tokens · Adaptive {} · Observer {}",
        r.statistics.adaptive_tokens, r.statistics.observer_tokens
    )?;
    for path in [
        "config.toml",
        "manifest.json",
        "events.jsonl",
        "baseline/stdout.log",
        "adaptive/transcript.jsonl",
        "observer/reports.jsonl",
        "tools/imports.log",
        "input/model.mps",
        "input/model.mps.gz",
    ] {
        let full = root.join(path);
        if full.is_file() {
            writeln!(out, "  {}", full.display())?;
        }
    }
    if r.solution_hash.is_some() && record.solution().is_ok() {
        let model = ["input/model.mps", "input/model.mps.gz"]
            .into_iter()
            .map(|s| root.join(s))
            .find(|p| p.is_file());
        let arg = model.map_or_else(
            || "\"model.mps\"".into(),
            |p| format!("'{}'", p.display().to_string().replace('\'', "'\"'\"'")),
        );
        writeln!(
            out,
            "{} · {} verify {arg} --run {}",
            t(
                "Check feasibility with the original file",
                "用求解时的原文件复核解的可行性"
            ),
            tui::command_name(),
            r.session_id
        )?;
    }
    Ok(())
}

pub(crate) fn read(command: RunsCommand) -> Result<u8> {
    tui::write_report(|out| match command {
        RunsCommand::List { limit, display } => list(
            out,
            limit.get(),
            display.format,
            Preferences::load(display.language).lang,
        ),
        RunsCommand::Show { id, display } => show(
            out,
            &id,
            display.format,
            Preferences::load(display.language).lang,
        ),
    })?;
    Ok(0)
}
