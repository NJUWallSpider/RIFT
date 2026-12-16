//! Host events and completed public messages share a timeline, but a draft
//! result or a research note must never change the official proof status.
use super::{feed::clean, text::Lang};
use crate::runtime::proof_updates::Updates;
use rift_core::{bounds::ObjectiveSense, exact};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use tokio::sync::watch;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Note,
    Review,
    Host,
    Draft,
    Passed,
    Warning,
}

pub struct Entry {
    pub ms: u64,
    pub kind: Kind,
    pub text: String,
}

#[derive(Default)]
pub struct ProofFeed {
    cursor: u64,
    message_cursor: u64,
    pub entries: VecDeque<Entry>,
    pub pending: BTreeMap<String, String>,
    pub exit: Option<bool>,
}

impl ProofFeed {
    pub fn poll(
        &mut self,
        reader: &mut watch::Receiver<Updates>,
        lang: Lang,
        sense: ObjectiveSense,
    ) -> bool {
        let (rows, messages) = {
            let feed = reader.borrow_and_update();
            (
                feed.since(&mut self.cursor),
                feed.messages_since(&mut self.message_cursor),
            )
        };
        if rows.is_empty() && messages.is_empty() {
            return false;
        }
        let mut batch: Vec<_> = rows
            .iter()
            .filter_map(|row| self.event(row, lang, sense))
            .collect();
        for message in messages {
            batch.push(Entry {
                ms: message.elapsed_ms,
                kind: if message.questions_adaptive() {
                    Kind::Review
                } else {
                    Kind::Note
                },
                text: clean(&message.text, 4096)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            });
        }
        batch.sort_by_key(|e| e.ms);
        self.entries.extend(batch);
        self.entries.drain(..self.entries.len().saturating_sub(128));
        true
    }

    fn event(&mut self, row: &Value, lang: Lang, sense: ObjectiveSense) -> Option<Entry> {
        let t = |en, zh| lang.pick(en, zh);
        let attempt = row["attempt_id"].as_str().unwrap_or_default();
        let subject = || {
            row["goal"].as_u64().map_or_else(
                || t("Independent", "独立提交").into(),
                |id| format!("G{id}"),
            )
        };
        let (kind, text) = match row["type"].as_str()? {
            "updates_skipped" => {
                // A completion may have fallen outside the live window.
                self.pending.clear();
                (
                    Kind::Warning,
                    format!(
                        "{} {}",
                        t("Skipped host updates", "跳过的宿主事件"),
                        row["count"]
                    ),
                )
            }
            "proof_started" => {
                self.exit = None;
                (Kind::Host, t("Research started", "开始研究原模型").into())
            }
            "proof_exited" => {
                let error = row["error"] == true;
                self.exit = Some(error);
                if error {
                    (
                        Kind::Warning,
                        t(
                            "Proof unavailable or interrupted",
                            "证明进程不可用或异常退出",
                        )
                        .into(),
                    )
                } else {
                    (Kind::Host, t("Research ended", "研究结束").into())
                }
            }
            "proof_goal_issued" => {
                let goal = &row["goal"];
                (
                    Kind::Host,
                    format!(
                        "{} G{} · {}",
                        t("Target", "证明目标"),
                        goal["id"],
                        target(lang, sense, goal["requested"].as_str())
                    ),
                )
            }
            "proof_goal_invalidated" => (
                Kind::Warning,
                format!(
                    "G{} · {}",
                    row["goal"],
                    t("Invalidated by a witness", "反例使目标失效")
                ),
            ),
            "refutation_submitted" => (
                Kind::Host,
                t(
                    "Counterexample submitted for checking",
                    "已提交候选反例，等待核验",
                )
                .into(),
            ),
            "claim_refuted" => (
                Kind::Warning,
                format!(
                    "{} #{}",
                    t("Counterexample refutes claim", "反例已推翻声明"),
                    row["claim_id"]
                ),
            ),
            "proof_submitted" => {
                let mut label = subject();
                if row["independent"] == true {
                    label += &format!(" · {}", target(lang, sense, row["requested"].as_str()));
                }
                self.pending.insert(attempt.into(), label.clone());
                (
                    Kind::Host,
                    format!(
                        "{label} · {}",
                        t("Sent for formal verification", "已提交正式核验")
                    ),
                )
            }
            "verification_progress" => {
                let label = self.pending.get(attempt).cloned().unwrap_or_else(subject);
                let secs = row["verification_ms"].as_u64()? / 1000;
                let name = crate::runtime::proof_updates::verification_stage(row, lang == Lang::Zh);
                (Kind::Host, format!("{label} · {name} · {secs} s"))
            }
            "proof_checked" => {
                let label = self.pending.remove(attempt).unwrap_or_else(subject);
                if row["code"] == "INCUMBENT_CONFLICT" {
                    (
                        Kind::Warning,
                        format!(
                            "{label} · {}",
                            t(
                                "Stopped due to incumbent conflict",
                                "与已核验可行解冲突，已停止核验"
                            )
                        ),
                    )
                } else if row["cancelled"] == true {
                    (
                        Kind::Host,
                        format!("{label} · {}", t("Verification cancelled", "核验已取消")),
                    )
                } else if row["verified"] == true {
                    (
                        Kind::Passed,
                        format!(
                            "{label} · {} {}{}",
                            t("VERIFT passed", "VERIFT 核验通过"),
                            row["level"].as_str().unwrap_or_default(),
                            reuse(lang, row)
                        ),
                    )
                } else {
                    (
                        Kind::Warning,
                        format!(
                            "{label} · {}",
                            t("Formal check did not pass", "正式核验未通过")
                        ),
                    )
                }
            }
            "draft" => {
                let op = match row["operation"].as_str() {
                    Some("check_lean") => t("Lean compilation", "Lean 编译"),
                    Some("prefetch") => t("Fact prefetch", "求解事实预取"),
                    _ => t("Draft verification", "草稿核验"),
                };
                let (kind, status) = match row["status"].as_str()? {
                    "preparing" => (Kind::Draft, t("running", "进行中")),
                    "checked" | "accepted" => (Kind::Draft, t("passed", "通过")),
                    "resolved" => (Kind::Draft, t("ready", "已就绪")),
                    _ => (Kind::Warning, t("unsuccessful", "未通过")),
                };
                let mut text = format!("{op} · {status}{}", reuse(lang, row));
                let error = &row["lean_error"];
                if let Some(file) = error["file"].as_str() {
                    text += &format!(
                        " · {file}:{}:{} · {}",
                        error["line"],
                        error["column"],
                        error["message"].as_str().unwrap_or_default()
                    );
                }
                (kind, text)
            }
            _ => return None,
        };
        Some(Entry {
            ms: row["elapsed_ms"].as_u64().unwrap_or_default(),
            kind,
            text,
        })
    }
}

pub fn reuse(lang: Lang, row: &Value) -> String {
    if row["theorem_hit"] == true {
        return lang.pick(" · reused theorem", " · 复用已证定理").into();
    }
    match row["fact_hits"].as_u64() {
        Some(n) if n > 0 => match lang {
            Lang::Zh => format!(" · 复用 {n} 条求解事实"),
            Lang::En => format!(" · {n} facts reused"),
        },
        _ => String::new(),
    }
}

pub fn target(lang: Lang, sense: ObjectiveSense, requested: Option<&str>) -> String {
    let Some(raw) = requested else {
        return lang.pick("Infeasibility", "不可行性").into();
    };
    // Shorten fractions only if the displayed decimal denotes the exact goal.
    let value = exact::rational(raw)
        .and_then(|q| {
            let s = exact::display(&q)?.get().to_string();
            (exact::decimal(&s).as_ref() == Some(&q)).then_some(s)
        })
        .unwrap_or_else(|| raw.to_owned());
    match sense {
        ObjectiveSense::Minimize => format!("{} ≥ {value}", lang.pick("Objective", "目标值")),
        ObjectiveSense::Maximize => format!("{} ≤ {value}", lang.pick("Objective", "目标值")),
    }
}
