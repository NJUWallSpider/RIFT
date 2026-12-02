//! Typed views of the session files the display follows.

use anyhow::Result;
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
};

const MAX_READ: u64 = 128 * 1024;
const MAX_LINE: usize = 16_384;
pub const TIMELINE_LIMIT: usize = 2_000;
const ACTIVITY_LIMIT: usize = 600;
const RAW_LIMIT: usize = 1_500;
const OUTPUT_TAIL: usize = 4_096;

/// Incremental reader that hands complete lines to a parser.
pub struct Tail {
    path: PathBuf,
    position: u64,
    pending: Vec<u8>,
}

impl Tail {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            position: 0,
            pending: Vec::new(),
        }
    }

    /// Returns whether any new bytes arrived.
    pub fn poll(&mut self, mut line: impl FnMut(&[u8])) -> Result<bool> {
        if self.path.as_os_str().is_empty() {
            return Ok(false);
        }
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let length = file.metadata()?.len();
        if length == self.position {
            return Ok(false);
        }
        if length < self.position {
            self.position = 0;
            self.pending.clear();
        }
        let skip = length - self.position > MAX_READ * 4;
        if skip {
            // A long backlog is cut to its tail; the session files keep everything.
            self.position = length - MAX_READ * 4;
            self.pending.clear();
        }
        file.seek(SeekFrom::Start(self.position))?;
        let mut data = Vec::new();
        file.take(MAX_READ * 4).read_to_end(&mut data)?;
        self.position += data.len() as u64;
        let start = if skip {
            data.iter()
                .position(|&byte| byte == b'\n')
                .map_or(data.len(), |index| index + 1)
        } else {
            0
        };
        self.pending.extend_from_slice(&data[start..]);
        let processed = self
            .pending
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |index| index + 1);
        let records: Vec<u8> = self.pending.drain(..processed).collect();
        if self.pending.len() > MAX_READ as usize {
            self.pending.clear();
        }
        for record in records.split(|&byte| byte == b'\n') {
            if !record.is_empty() {
                line(record);
            }
        }
        Ok(true)
    }
}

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

/// Claim facts kept so later verification lines can name their lane and kind.
#[derive(Default)]
pub struct Timeline {
    pub entries: VecDeque<Entry>,
    claims: std::collections::HashMap<u64, (Who, &'static str)>,
    lang_zh: bool,
    limit: usize,
    /// Live runs fold bound updates together; replay keeps every entry so it can seek.
    coalesce: bool,
}

impl Timeline {
    pub fn new(zh: bool) -> Self {
        Self {
            lang_zh: zh,
            limit: TIMELINE_LIMIT,
            coalesce: true,
            ..Self::default()
        }
    }

    /// Unbounded and uncoalesced, for replay.
    pub fn complete(zh: bool) -> Self {
        Self {
            lang_zh: zh,
            limit: usize::MAX,
            coalesce: false,
            ..Self::default()
        }
    }

    pub fn push_line(&mut self, bytes: &[u8]) {
        let Ok(event) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        for mut entry in self.parse(&event) {
            // A run of bound updates reads as one line; only quiet entries may sit between.
            if self.coalesce
                && entry.key.is_some()
                && let Some(index) = self
                    .entries
                    .iter()
                    .rposition(|e| e.key == entry.key || e.severity != Severity::Quiet)
                && self.entries[index].key == entry.key
            {
                // Updating in place keeps entry counts monotonic, which replay relies on.
                entry.repeats = self.entries[index].repeats + 1;
                entry.ms = self.entries[index].ms.max(entry.ms);
                self.entries[index] = entry;
                continue;
            }
            if self.entries.len() == self.limit {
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
                let accepted_now = effects(event).any(|effect| {
                    effect["type"] == "claim_changed" && effect["disposition"] == "accepted"
                });
                if accepted_now && kind == "dual" {
                    out.push(Entry {
                        key: Some(if who == Who::Baseline {
                            "dual-baseline"
                        } else {
                            "dual-adaptive"
                        }),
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
                let mut text = format!(
                    "{} {}",
                    self.t("Lane exited:", "路线结束："),
                    kind.replace('_', " ")
                );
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

#[derive(Clone, Debug, PartialEq)]
pub enum ActivityKind {
    Message,
    Command {
        command: String,
        exit: Option<i64>,
        output: String,
    },
    Files(Vec<String>),
    Thinking,
    Error,
    Turn,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub id: String,
    pub kind: ActivityKind,
    pub text: String,
    pub started_ms: Option<u64>,
    pub finished_ms: Option<u64>,
    pub running: bool,
}

#[derive(Default)]
pub struct Transcript {
    pub items: VecDeque<Activity>,
    /// Wall-clock origin of the transcript in Unix milliseconds.
    pub origin: Option<u64>,
    pub turn_running: bool,
}

impl Transcript {
    pub fn push_line(&mut self, bytes: &[u8]) {
        let Ok(frame) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        let params = &frame["params"];
        let emitted = frame["emittedAtMs"].as_u64();
        if self.origin.is_none() {
            self.origin = emitted;
        }
        match frame["method"].as_str().unwrap_or_default() {
            "turn/started" => self.turn_running = true,
            "turn/completed" => {
                self.turn_running = false;
                for item in &mut self.items {
                    item.running = false;
                }
                let status = params["turn"]["status"].as_str().unwrap_or("completed");
                self.add(Activity {
                    id: String::new(),
                    kind: ActivityKind::Turn,
                    text: status.into(),
                    started_ms: emitted,
                    finished_ms: emitted,
                    running: false,
                });
            }
            "item/started" | "item/completed" => {
                let item = &params["item"];
                let done = frame["method"] == "item/completed";
                self.item(item, done, emitted);
            }
            "item/agentMessage/delta" | "item/commandExecution/outputDelta" => {
                let id = params["itemId"].as_str().unwrap_or_default();
                let delta = params["delta"].as_str().unwrap_or_default();
                if let Some(item) = self.items.iter_mut().rev().find(|item| item.id == id) {
                    match &mut item.kind {
                        ActivityKind::Command { output, .. } => push_tail(output, delta),
                        _ => {
                            item.text.push_str(delta);
                            item.text = clean(&item.text, MAX_LINE);
                        }
                    }
                }
            }
            "error" => {
                let error = &params["error"];
                let mut text = error["message"].as_str().unwrap_or("error").to_owned();
                if let Some(more) = error["additionalDetails"].as_str() {
                    text.push_str(" · ");
                    text.push_str(more);
                }
                self.add(Activity {
                    id: String::new(),
                    kind: ActivityKind::Error,
                    text: clean(&text, 400),
                    started_ms: emitted,
                    finished_ms: emitted,
                    running: false,
                });
            }
            _ => {}
        }
    }

    fn item(&mut self, item: &Value, done: bool, emitted: Option<u64>) {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        let kind = match item["type"].as_str().unwrap_or_default() {
            "agentMessage" => ActivityKind::Message,
            "commandExecution" => ActivityKind::Command {
                command: command_text(item["command"].as_str().unwrap_or_default()),
                exit: item["exitCode"].as_i64(),
                output: String::new(),
            },
            "fileChange" => ActivityKind::Files(
                item["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|change| change["path"].as_str())
                    .map(|path| {
                        path.rsplit_once("/workspace/")
                            .map_or(path, |(_, rest)| rest)
                            .to_owned()
                    })
                    .collect(),
            ),
            "reasoning" => ActivityKind::Thinking,
            _ => return,
        };
        let started = item["startedAtMs"].as_u64().or(emitted);
        let finished = item["completedAtMs"].as_u64().filter(|_| done);
        if let Some(existing) = self.items.iter_mut().rev().find(|i| i.id == id) {
            existing.running = !done;
            existing.finished_ms = finished.or(existing.finished_ms);
            if let (ActivityKind::Command { exit, output, .. }, true) = (&mut existing.kind, done) {
                *exit = item["exitCode"].as_i64();
                if let Some(full) = item["aggregatedOutput"].as_str() {
                    output.clear();
                    push_tail(output, full);
                }
            }
            if done && let Some(text) = item["text"].as_str() {
                existing.text = clean(text, MAX_LINE);
            }
            return;
        }
        let mut activity = Activity {
            id,
            kind,
            text: clean(item["text"].as_str().unwrap_or_default(), MAX_LINE),
            started_ms: started,
            finished_ms: finished,
            running: !done,
        };
        if let (ActivityKind::Command { output, .. }, Some(full)) =
            (&mut activity.kind, item["aggregatedOutput"].as_str())
        {
            push_tail(output, full);
        }
        self.add(activity);
    }

    fn add(&mut self, activity: Activity) {
        if self.items.len() == ACTIVITY_LIMIT {
            self.items.pop_front();
        }
        self.items.push_back(activity);
    }

    /// The item the agent is working on now, if any.
    pub fn current(&self) -> Option<&Activity> {
        self.items
            .iter()
            .rev()
            .find(|item| item.running && !matches!(item.kind, ActivityKind::Turn))
    }

    pub fn commands(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.kind, ActivityKind::Command { .. }))
            .count()
    }

    pub fn last_message(&self) -> Option<&Activity> {
        self.items
            .iter()
            .rev()
            .find(|item| matches!(item.kind, ActivityKind::Message) && !item.text.trim().is_empty())
    }
}

fn push_tail(buffer: &mut String, delta: &str) {
    buffer.push_str(&clean(delta, OUTPUT_TAIL * 4));
    if buffer.len() > OUTPUT_TAIL {
        let cut = buffer.ceil_char_boundary(buffer.len() - OUTPUT_TAIL);
        buffer.drain(..cut);
    }
}

/// Unwraps `/bin/zsh -c '…'` so the agent's own command is shown.
fn command_text(raw: &str) -> String {
    let inner = [
        "/bin/zsh -lc ",
        "/bin/zsh -c ",
        "/bin/bash -lc ",
        "/bin/bash -c ",
        "bash -lc ",
    ]
    .iter()
    .find_map(|prefix| raw.strip_prefix(prefix))
    .map(|rest| {
        rest.strip_prefix('\'')
            .and_then(|r| r.strip_suffix('\''))
            .or_else(|| rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')))
            .unwrap_or(rest)
    })
    .unwrap_or(raw);
    clean(inner.trim(), 2_000)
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
            r#"{"id":3,"elapsed_ms":25,"type":"claim_received","lane":"baseline","claim":{"type":"dual_bound","value":4.0,"evidence":null},"effects":[{"type":"claim_changed","claim_id":3,"disposition":"accepted","verification_error":null}]}"#,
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
    fn transcript_tracks_running_commands_and_messages() {
        let mut transcript = Transcript::default();
        for line in [
            r#"{"method":"turn/started","params":{"turn":{}},"emittedAtMs":1000}"#,
            r#"{"method":"item/started","params":{"item":{"type":"agentMessage","id":"m1","text":"","startedAtMs":1100}},"emittedAtMs":1100}"#,
            r#"{"method":"item/agentMessage/delta","params":{"itemId":"m1","delta":"Inspecting "},"emittedAtMs":1101}"#,
            r#"{"method":"item/agentMessage/delta","params":{"itemId":"m1","delta":"the model."},"emittedAtMs":1102}"#,
            r#"{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m1","text":"Inspecting the model.","startedAtMs":1100,"completedAtMs":1150}},"emittedAtMs":1150}"#,
            r#"{"method":"item/started","params":{"item":{"type":"commandExecution","id":"c1","command":"/bin/zsh -c 'python solve.py'","startedAtMs":1200}},"emittedAtMs":1200}"#,
            r#"{"method":"item/commandExecution/outputDelta","params":{"itemId":"c1","delta":"iter 1\n"},"emittedAtMs":1300}"#,
        ] {
            transcript.push_line(line.as_bytes());
        }
        assert_eq!(transcript.items[0].text, "Inspecting the model.");
        let current = transcript.current().expect("running command");
        assert!(matches!(
            &current.kind,
            ActivityKind::Command { command, output, exit: None }
                if command == "python solve.py" && output == "iter 1\n"
        ));
        transcript.push_line(
            br#"{"method":"item/completed","params":{"item":{"type":"commandExecution","id":"c1","command":"x","exitCode":0,"aggregatedOutput":"iter 1\ndone\n","startedAtMs":1200,"completedAtMs":2400}},"emittedAtMs":2400}"#,
        );
        assert!(transcript.current().is_none());
        assert_eq!(transcript.items[1].finished_ms, Some(2400));
        assert_eq!(transcript.commands(), 1);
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
    fn live_runs_fold_bound_updates_and_replay_keeps_them() {
        let lines = [
            dual(1, 1.0),
            r#"{"id":2,"elapsed_ms":2000,"type":"baseline_status_reported","native_status":"x"}"#
                .into(),
            dual(3, 2.0),
            dual(4, 3.0),
        ];
        let mut live = Timeline::new(false);
        let mut replay = Timeline::complete(false);
        for line in &lines {
            live.push_line(line.as_bytes());
            replay.push_line(line.as_bytes());
        }
        let folded: Vec<_> = live
            .entries
            .iter()
            .filter(|e| e.mark == Mark::Accepted)
            .collect();
        assert_eq!(folded.len(), 1);
        assert_eq!((folded[0].repeats, folded[0].value), (3, Some(3.0)));
        assert_eq!(
            replay
                .entries
                .iter()
                .filter(|e| e.mark == Mark::Accepted)
                .count(),
            3
        );
    }
}
