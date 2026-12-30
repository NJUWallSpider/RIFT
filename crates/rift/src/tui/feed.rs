//! Typed views of the session files the display follows.

use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

const MAX_LINE: usize = 16_384;
pub const TIMELINE_LIMIT: usize = 2_000;
const RAW_LIMIT: usize = 1_500;

pub fn clean(text: &str, limit: usize) -> String {
    let mut out: String = text
        .chars()
        .filter(|&ch| ch == '\n' || ch == '\t' || !ch.is_control())
        .map(|ch| if ch == '\t' { ' ' } else { ch })
        .collect();
    if out.len() > limit {
        let cut = out.floor_char_boundary(limit);
        out.truncate(cut);
        out.push('…');
    }
    out
}

// ---------------------------------------------------------------- Timeline

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Quiet,
    Info,
    Good,
    Warn,
    Bad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Baseline,
    Adaptive,
    Binding,
    Observer,
    Controller,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Start,
    Claim,
    Accepted,
    Rejected,
    Revoked,
    Feedback,
    Exit,
    Status,
    Report,
    Stop,
    Done,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub ms: u64,
    pub who: Who,
    pub mark: Mark,
    pub severity: Severity,
    pub text: String,
    /// Objective value of an accepted primal solution or dual bound.
    pub value: Option<f64>,
    /// Consecutive entries with the same key collapse into one, counting repeats.
    pub key: Option<&'static str>,
    pub repeats: u32,
}

/// Per-goal timing is separate from the run-wide proof submission count.
#[derive(Debug, Default)]
pub struct GoalProgress {
    pub id: u64,
    pub published_ms: Option<u64>,
    pub ready_ms: Option<u64>,
    pub submitted_ms: Option<u64>,
}

impl GoalProgress {
    fn record(&mut self, event: &Value, ms: u64) {
        let Some(id) = event["goal_id"].as_u64() else {
            return;
        };
        // Goal IDs are increasing event IDs. Ignore late activity for an old goal.
        if id < self.id {
            return;
        }
        if id != self.id {
            *self = Self {
                id,
                ..Self::default()
            };
        }
        match event["type"].as_str() {
            Some("proof_goal_published") => {
                self.published_ms.get_or_insert(ms);
            }
            Some("proof_goal_ready") => {
                self.ready_ms.get_or_insert(ms);
            }
            Some("proof_submitted") => self.submitted_ms = Some(ms),
            _ => {}
        }
    }
}

/// Claim facts kept so later verification lines can name their lane and kind.
#[derive(Default)]
pub struct Timeline {
    pub goal: GoalProgress,
    pub entries: VecDeque<Entry>,
    claims: BTreeMap<u64, (Who, &'static str)>,
    lang_zh: bool,
}

impl Timeline {
    pub fn new(zh: bool) -> Self {
        Self {
            lang_zh: zh,
            ..Self::default()
        }
    }

    pub fn push_line(&mut self, bytes: &[u8]) {
        let Ok(event) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        for mut entry in self.parse(&event) {
            // A run of bound updates reads as one line; only quiet entries may sit between.
            if entry.key.is_some()
                && let Some(index) = self
                    .entries
                    .iter()
                    .rposition(|e| e.key == entry.key || e.severity != Severity::Quiet)
                && self.entries[index].key == entry.key
            {
                entry.repeats = self.entries[index].repeats + 1;
                entry.ms = self.entries[index].ms.max(entry.ms);
                self.entries[index] = entry;
                continue;
            }
            if self.entries.len() == TIMELINE_LIMIT {
                self.entries.pop_front();
            }
            self.entries.push_back(entry);
        }
    }

    fn t(&self, en: &'static str, zh: &'static str) -> &'static str {
        if self.lang_zh { zh } else { en }
    }

    fn parse(&mut self, event: &Value) -> Vec<Entry> {
        let id = event["id"].as_u64().unwrap_or_default();
        let ms = event["elapsed_ms"].as_u64().unwrap_or_default();
        self.goal.record(event, ms);
        let who = match event["lane"].as_str() {
            Some("baseline") => Who::Baseline,
            Some("adaptive") => Who::Adaptive,
            _ => Who::Controller,
        };
        let entry = |who, mark, severity, text: String, value| Entry {
            id,
            ms,
            who,
            mark,
            severity,
            text,
            value,
            key: None,
            repeats: 1,
        };
        let mut out = Vec::new();
        match event["type"].as_str().unwrap_or_default() {
            "session_started" => out.push(entry(
                Who::Controller,
                Mark::Start,
                Severity::Quiet,
                self.t("Session started", "会话开始").into(),
                None,
            )),
            "lane_started" => out.push(entry(
                who,
                Mark::Start,
                Severity::Info,
                self.t("Lane started", "路线启动").into(),
                None,
            )),
            "binding_updated" => {
                let check = &event["binding"];
                let (severity, status) = match check["status"].as_str() {
                    Some("checking") => (Severity::Info, self.t("checking", "核对中")),
                    Some("passed") => (Severity::Good, self.t("matched", "一致")),
                    Some("failed") => (Severity::Warn, self.t("failed", "未通过")),
                    Some("interrupted") => (Severity::Quiet, self.t("interrupted", "已中断")),
                    _ => return out,
                };
                out.push(entry(
                    Who::Binding,
                    Mark::Status,
                    severity,
                    format!(
                        "{} #{} · {status}",
                        self.t("Model binding", "模型绑定"),
                        check["revision"]
                    ),
                    None,
                ));
            }
            "proof_goal_published"
            | "proof_goal_ready"
            | "proof_submitted"
            | "replay_completed"
            | "proof_goal_failed" => {
                let (severity, label) = match event["type"].as_str() {
                    Some("proof_goal_published") => (
                        Severity::Info,
                        self.t("Proof goal published", "已发布证明目标"),
                    ),
                    Some("proof_goal_ready") => {
                        (Severity::Info, self.t("Ready for proof", "证明目标已就绪"))
                    }
                    Some("proof_submitted") => {
                        (Severity::Info, self.t("Proof submitted", "已提交证明"))
                    }
                    Some("replay_completed") if event["outcome"]["error"].is_null() => (
                        Severity::Info,
                        self.t("Independent check completed", "独立核验结束"),
                    ),
                    _ => (Severity::Warn, self.t("Proof check failed", "证明验收失败")),
                };
                out.push(entry(
                    if event["type"] == "proof_submitted" {
                        Who::Adaptive
                    } else {
                        Who::Controller
                    },
                    Mark::Status,
                    severity,
                    format!("{label} G{}", event["goal_id"]),
                    None,
                ));
            }
            "claim_received" => {
                let claim = &event["claim"];
                let (kind, text) = match claim["type"].as_str().unwrap_or_default() {
                    "primal_solution" => (
                        "primal",
                        self.t("Submitted a solution", "提交可行解").to_string(),
                    ),
                    "dual_bound" => (
                        "dual",
                        format!(
                            "{} {}",
                            self.t("Claimed dual bound", "声明对偶界"),
                            number(&claim["value"])
                        ),
                    ),
                    "infeasible" => (
                        "infeasible",
                        self.t("Claimed infeasible", "声明不可行").into(),
                    ),
                    "optimal" => (
                        "optimal",
                        format!(
                            "{} {}",
                            self.t("Claimed optimal at", "声明最优，界为"),
                            number(&claim["bound"])
                        ),
                    ),
                    "unbounded" => ("unbounded", self.t("Claimed unbounded", "声明无界").into()),
                    "retract" => (
                        "retract",
                        format!(
                            "{} #{}",
                            self.t("Retracted claim", "撤回声明"),
                            claim["claim_id"]
                        ),
                    ),
                    _ => ("claim", self.t("Claim", "声明").into()),
                };
                self.claims.insert(id, (who, kind));
                if self.claims.len() > TIMELINE_LIMIT {
                    self.claims.pop_first();
                }
                let accepted_now = effects(event).any(|effect| {
                    effect["type"] == "claim_changed" && effect["disposition"] == "accepted"
                });
                if accepted_now && kind == "dual" && who == Who::Baseline {
                    out.push(Entry {
                        key: Some("dual-baseline"),
                        ..entry(
                            who,
                            Mark::Accepted,
                            Severity::Good,
                            format!(
                                "{} {}",
                                self.t("Dual bound accepted", "对偶界已接受"),
                                number(&claim["value"])
                            ),
                            claim["value"].as_f64(),
                        )
                    });
                } else if !(kind == "primal" && who == Who::Baseline) {
                    // Baseline solutions are frequent; their verification line is enough.
                    out.push(entry(who, Mark::Claim, Severity::Info, text, None));
                }
            }
            "solution_verified" => {
                let claim = event["claim_id"].as_u64().unwrap_or_default();
                let (who, _) = self
                    .claims
                    .get(&claim)
                    .copied()
                    .unwrap_or((Who::Controller, "primal"));
                let result = &event["result"];
                if result["status"] == "accepted" {
                    let objective = &result["solution"]["objective"];
                    out.push(entry(
                        who,
                        Mark::Accepted,
                        Severity::Good,
                        format!(
                            "{} {}",
                            self.t("Solution verified", "可行解已核验"),
                            number(objective)
                        ),
                        objective.as_f64(),
                    ));
                } else {
                    let error = &result["error"];
                    let detail = error["diagnostics"]
                        .as_str()
                        .or(error["message"].as_str())
                        .or(error["reason"].as_str())
                        .unwrap_or_default();
                    out.push(entry(
                        who,
                        Mark::Rejected,
                        Severity::Bad,
                        format!(
                            "{} {}",
                            self.t("Solution rejected:", "可行解被拒绝："),
                            first_line(detail, 160)
                        ),
                        None,
                    ));
                }
            }
            "lane_exited" => {
                let exit = &event["exit"];
                let kind = exit["kind"].as_str().unwrap_or_default();
                let severity = match kind {
                    "completed" => Severity::Info,
                    "cancelled" => Severity::Quiet,
                    _ => Severity::Warn,
                };
                let label = match kind {
                    "completed" => self.t("completed", "已完成"),
                    "cancelled" => self.t("stopped", "已停止"),
                    "failed" => self.t("failed", "失败"),
                    "resource_limited" => self.t("resource limited", "资源受限"),
                    _ => kind,
                };
                let mut text = format!("{}{label}", self.t("Lane exited: ", "路线结束："));
                for key in ["native_status", "detail"] {
                    if let Some(detail) = exit[key].as_str() {
                        text.push_str(" · ");
                        text.push_str(&first_line(detail, 120));
                    }
                }
                out.push(entry(who, Mark::Exit, severity, text, None));
            }
            "baseline_status_reported" => out.push(Entry {
                key: Some("status"),
                ..entry(
                    Who::Baseline,
                    Mark::Status,
                    Severity::Quiet,
                    format!(
                        "{} {}",
                        self.t("Solver status", "求解器状态"),
                        event["native_status"].as_str().unwrap_or_default()
                    ),
                    None,
                )
            }),
            "adaptive_blocked" | "adaptive_resumed" | "adaptive_resume_failed" => {
                let (severity, label) = match event["type"].as_str() {
                    Some("adaptive_blocked") => {
                        (Severity::Warn, self.t("Agent blocked", "Agent 已阻塞"))
                    }
                    Some("adaptive_resumed") => {
                        (Severity::Good, self.t("Agent resumed", "Agent 已恢复"))
                    }
                    _ => (Severity::Bad, self.t("Resume failed", "恢复失败")),
                };
                let mut text = format!("{label} #{}", event["block"]);
                if let Some(detail) = event["detail"].as_str() {
                    text.push_str(&format!(" · {}", first_line(detail, 120)));
                }
                out.push(entry(Who::Adaptive, Mark::Status, severity, text, None));
            }
            "adaptive_model_selected" => out.push(entry(
                Who::Adaptive,
                Mark::Start,
                Severity::Quiet,
                format!(
                    "{} {}",
                    self.t("Model", "模型"),
                    event["model"].as_str().unwrap_or_default()
                ),
                None,
            )),
            "observer_started" => out.push(entry(
                Who::Observer,
                Mark::Start,
                Severity::Quiet,
                self.t("Observer started", "观察员启动").into(),
                None,
            )),
            "observer_report" => out.push(entry(
                Who::Observer,
                Mark::Report,
                Severity::Quiet,
                first_line(event["text"].as_str().unwrap_or_default(), 200),
                None,
            )),
            "deadline_reached" => out.push(entry(
                Who::Controller,
                Mark::Stop,
                Severity::Warn,
                self.t("Time limit reached", "到达时间上限").into(),
                None,
            )),
            "cancellation_requested" => out.push(entry(
                Who::Controller,
                Mark::Stop,
                Severity::Warn,
                self.t("Cancellation requested", "用户请求取消").into(),
                None,
            )),
            "runtime_failed" => out.push(entry(
                Who::Controller,
                Mark::Stop,
                Severity::Bad,
                format!(
                    "{} {}",
                    self.t("Runtime failed:", "运行失败："),
                    first_line(event["detail"].as_str().unwrap_or_default(), 160)
                ),
                None,
            )),
            "finalization_completed" => out.push(entry(
                Who::Controller,
                Mark::Done,
                Severity::Info,
                self.t("Session finished", "会话结束").into(),
                None,
            )),
            _ => {}
        }
        for effect in effects(event) {
            match effect["type"].as_str() {
                Some("claim_changed") if effect["disposition"] == "revoked" => {
                    let claim = effect["claim_id"].as_u64().unwrap_or_default();
                    let who = self.claims.get(&claim).map_or(Who::Controller, |c| c.0);
                    out.push(entry(
                        who,
                        Mark::Revoked,
                        Severity::Warn,
                        format!("{} #{claim}", self.t("Claim revoked", "声明被撤销")),
                        None,
                    ));
                }
                Some("claim_changed")
                    if effect["disposition"] == "rejected" && event["type"] == "claim_received" =>
                {
                    out.push(entry(
                        who,
                        Mark::Rejected,
                        Severity::Bad,
                        self.t("Claim rejected", "声明被拒绝").into(),
                        None,
                    ));
                }
                Some("begin_finalization") => {
                    let stop = &effect["termination"];
                    let detail = match stop["trust"].as_str() {
                        Some("lean_replayed") => self.t(
                            "Stop supported by an independently checked proof",
                            "独立核验通过，依据证明终止",
                        ),
                        Some("solver_reported") => {
                            self.t("Stop supported by Baseline", "依据基线结论终止")
                        }
                        Some("agent_reported") => self.t(
                            "Stop on agent report without proof",
                            "依据未经验收的 Agent 报告终止",
                        ),
                        _ => continue,
                    };
                    out.push(entry(
                        Who::Controller,
                        Mark::Done,
                        Severity::Info,
                        detail.into(),
                        None,
                    ));
                }
                Some("resume_adaptive") => {
                    let why = match effect["reason"].as_str() {
                        Some("first_block") => self.t("first block", "首次阻塞"),
                        Some("bounds_improved") => self.t("better bounds", "界已改善"),
                        Some("binding_finished") => self.t("binding result", "绑定已有结果"),
                        Some("proof_goal") => self.t("new proof goal", "新证明目标"),
                        Some("proof_rejected") => self.t("proof rejected", "证明未通过"),
                        _ => self.t("claims changed", "数学报告变化"),
                    };
                    out.push(entry(
                        Who::Controller,
                        Mark::Status,
                        Severity::Info,
                        format!("{} · {why}", self.t("Resuming Agent", "正在恢复 Agent")),
                        None,
                    ));
                }
                Some("notify_adaptive") => {
                    let feedback = &effect["feedback"];
                    out.push(entry(
                        Who::Adaptive,
                        Mark::Feedback,
                        Severity::Warn,
                        format!(
                            "{} {}",
                            self.t("Feedback:", "反馈："),
                            first_line(feedback["detail"].as_str().unwrap_or_default(), 160)
                        ),
                        None,
                    ));
                }
                Some("corrected_dual") => out.push(entry(
                    who,
                    Mark::Status,
                    Severity::Warn,
                    format!(
                        "{} {} → {}",
                        self.t("Dual corrected", "对偶界被修正"),
                        number(&effect["reported"]),
                        number(&effect["effective"])
                    ),
                    None,
                )),
                _ => {}
            }
        }
        out
    }
}

fn effects(event: &Value) -> impl Iterator<Item = &Value> {
    event["effects"].as_array().into_iter().flatten()
}

fn number(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "—".into(), super::render::format::value)
}

pub fn first_line(text: &str, limit: usize) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    clean(line.trim(), limit)
}

// ---------------------------------------------------------------- Adaptive

/// The agent's own words, from its transcript. Tool calls and their output are
/// left to the Observer, which summarises them.
#[derive(Default)]
pub struct Transcript {
    /// The most recent agent message, complete or still streaming.
    pub message: String,
    current: String,
    pub thinking: bool,
}

impl Transcript {
    pub fn push_line(&mut self, bytes: &[u8]) {
        let Ok(frame) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        let params = &frame["params"];
        let item = &params["item"];
        match frame["method"].as_str().unwrap_or_default() {
            "item/started" if item["type"] == "agentMessage" => self.current.clear(),
            "item/started" if item["type"] == "reasoning" => self.thinking = true,
            "item/completed" if item["type"] == "reasoning" => self.thinking = false,
            "item/agentMessage/delta" => {
                if let Some(delta) = params["delta"].as_str() {
                    self.current.push_str(delta);
                    self.current = clean(&self.current, MAX_LINE);
                    self.publish();
                }
            }
            "item/completed" if item["type"] == "agentMessage" => {
                if let Some(text) = item["text"].as_str() {
                    self.current = clean(text, MAX_LINE);
                }
                self.publish();
            }
            "turn/completed" => self.thinking = false,
            _ => {}
        }
    }

    fn publish(&mut self) {
        if !self.current.trim().is_empty() {
            self.message.clone_from(&self.current);
        }
    }
}

// ---------------------------------------------------------------- Observer

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub ms: u64,
    pub text: String,
}

#[derive(Default)]
pub struct Reports(pub VecDeque<Report>);

impl Reports {
    pub fn push_line(&mut self, bytes: &[u8]) {
        let Ok(record) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        if let Some(text) = record["text"].as_str() {
            self.push(record["elapsed_ms"].as_u64().unwrap_or_default(), text);
        }
    }

    pub fn push(&mut self, ms: u64, text: &str) {
        if self.0.len() == 200 {
            self.0.pop_front();
        }
        self.0.push_back(Report {
            ms,
            text: clean(text.trim(), MAX_LINE),
        });
    }
}

// ---------------------------------------------------------------- Baseline

#[derive(Default)]
pub struct RawLog(pub VecDeque<String>);

impl RawLog {
    pub fn push_line(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        if self.0.len() == RAW_LIMIT {
            self.0.pop_front();
        }
        self.0.push_back(clean(text.trim_end(), 600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline(lines: &[&str]) -> Vec<Entry> {
        let mut timeline = Timeline::new(false);
        for line in lines {
            timeline.push_line(line.as_bytes());
        }
        timeline.entries.into_iter().collect()
    }

    #[test]
    fn journal_lines_become_typed_entries() {
        let entries = timeline(&[
            r#"{"id":1,"elapsed_ms":0,"type":"session_started"}"#,
            r#"{"id":2,"elapsed_ms":20,"type":"resource_sample","usage":{}}"#,
            r#"{"id":3,"elapsed_ms":25,"type":"claim_received","lane":"baseline","claim":{"type":"dual_bound","value":4.0},"effects":[{"type":"claim_changed","claim_id":3,"disposition":"accepted","verification_error":null}]}"#,
            r#"{"id":4,"elapsed_ms":29,"type":"claim_received","lane":"adaptive","claim":{"type":"primal_solution","solution":"ab"},"effects":[{"type":"verify_solution","claim_id":4,"solution":"ab"}]}"#,
            r#"{"id":5,"elapsed_ms":33,"type":"solution_verified","claim_id":4,"submitted_artifact":"ab","result":{"status":"accepted","solution":{"objective":4.5}}}"#,
            r#"{"id":6,"elapsed_ms":40,"type":"claim_received","lane":"adaptive","claim":{"type":"primal_solution","solution":"cd"},"effects":[]}"#,
            r#"{"id":7,"elapsed_ms":41,"type":"solution_verified","claim_id":6,"submitted_artifact":"cd","result":{"status":"rejected","error":{"reason":"miplib_rejected","diagnostics":"row R12 violated by 3\nmore"}},"effects":[{"type":"notify_adaptive","feedback":{"kind":"rejected_claim","detail":"candidate rejected"}},{"type":"claim_changed","claim_id":6,"disposition":"rejected"}]}"#,
            r#"{"id":8,"elapsed_ms":50,"type":"token_usage_updated","agent":"adaptive"}"#,
        ]);
        let marks: Vec<_> = entries.iter().map(|e| (e.who, e.mark)).collect();
        assert_eq!(
            marks,
            [
                (Who::Controller, Mark::Start),
                (Who::Baseline, Mark::Accepted),
                (Who::Adaptive, Mark::Claim),
                (Who::Adaptive, Mark::Accepted),
                (Who::Adaptive, Mark::Claim),
                (Who::Adaptive, Mark::Rejected),
                (Who::Adaptive, Mark::Feedback),
            ]
        );
        assert_eq!(entries[3].value, Some(4.5));
        assert!(entries[5].text.ends_with("row R12 violated by 3"));
    }

    #[test]
    fn recovery_timeline_distinguishes_request_from_actual_turn() {
        let entries = timeline(&[
            r#"{"type":"adaptive_blocked","block":1}"#,
            r#"{"type":"adaptive_idle","block":1,"effects":[{"type":"resume_adaptive","block":1,"reason":"first_block"}]}"#,
            r#"{"type":"adaptive_resumed","block":1}"#,
        ]);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].severity, Severity::Warn);
        assert!(entries[1].text.contains("first block"));
        assert_eq!(entries[2].severity, Severity::Good);
    }

    #[test]
    fn timing_resets_when_a_new_goal_replaces_a_submitted_one() {
        let mut timeline = Timeline::new(false);
        for line in [
            r#"{"elapsed_ms":10,"type":"proof_goal_published","goal_id":1}"#,
            r#"{"elapsed_ms":20,"type":"proof_goal_ready","goal_id":1}"#,
            r#"{"elapsed_ms":22,"type":"proof_submitted","goal_id":1}"#,
        ] {
            timeline.push_line(line.as_bytes());
        }
        assert_eq!(timeline.goal.ready_ms, Some(20));
        assert_eq!(timeline.goal.submitted_ms, Some(22));
        timeline.push_line(br#"{"elapsed_ms":50,"type":"proof_goal_published","goal_id":7}"#);
        timeline.push_line(br#"{"elapsed_ms":70,"type":"proof_goal_ready","goal_id":1}"#);
        assert_eq!(timeline.goal.id, 7);
        assert_eq!(timeline.goal.published_ms, Some(50));
        assert_eq!(timeline.goal.ready_ms, None);
        assert_eq!(timeline.goal.submitted_ms, None);
    }

    #[test]
    fn transcript_keeps_only_the_latest_agent_message() {
        let mut transcript = Transcript::default();
        for line in [
            r#"{"method":"item/started","params":{"item":{"type":"agentMessage","id":"m1"}}}"#,
            r#"{"method":"item/agentMessage/delta","params":{"itemId":"m1","delta":"Inspecting "}}"#,
            r#"{"method":"item/agentMessage/delta","params":{"itemId":"m1","delta":"the model."}}"#,
            r#"{"method":"item/started","params":{"item":{"type":"commandExecution","id":"c1","command":"python solve.py"}}}"#,
            r#"{"method":"item/commandExecution/outputDelta","params":{"itemId":"c1","delta":"iter 1\n"}}"#,
            r#"{"method":"item/started","params":{"item":{"type":"reasoning","id":"r1"}}}"#,
        ] {
            transcript.push_line(line.as_bytes());
        }
        assert_eq!(transcript.message, "Inspecting the model.");
        assert!(transcript.thinking);
        transcript.push_line(
            br#"{"method":"item/started","params":{"item":{"type":"agentMessage","id":"m2"}}}"#,
        );
        assert_eq!(
            transcript.message, "Inspecting the model.",
            "an empty new message keeps the old one"
        );
        transcript.push_line(br#"{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m2","text":"Switching to a Lagrangian bound."}}}"#);
        assert_eq!(transcript.message, "Switching to a Lagrangian bound.");
    }
}

#[cfg(test)]
mod coalescing {
    use super::*;

    fn dual(id: u64, value: f64) -> String {
        format!(
            r#"{{"id":{id},"elapsed_ms":{id}000,"type":"claim_received","lane":"baseline","claim":{{"type":"dual_bound","value":{value}}},"effects":[{{"type":"claim_changed","claim_id":{id},"disposition":"accepted"}}]}}"#
        )
    }

    #[test]
    fn timeline_folds_bound_updates() {
        let lines = [
            dual(1, 1.0),
            r#"{"id":2,"elapsed_ms":2000,"type":"baseline_status_reported","native_status":"x"}"#
                .into(),
            dual(3, 2.0),
            dual(4, 3.0),
        ];
        let mut live = Timeline::new(false);
        for line in &lines {
            live.push_line(line.as_bytes());
        }
        let folded: Vec<_> = live
            .entries
            .iter()
            .filter(|e| e.mark == Mark::Accepted)
            .collect();
        assert_eq!(folded.len(), 1);
        assert_eq!((folded[0].repeats, folded[0].value), (3, Some(3.0)));
    }
}
