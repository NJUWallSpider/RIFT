//! Lossy, read-only progress for Observer and the TUI. Nothing on this path can
//! acknowledge an attempt, change a decision or backpressure the workers.
use rift_core::{controller::Effect, event::Event};
use serde_json::{Value, json};
use std::collections::{BTreeSet, VecDeque};
use tokio::sync::watch;

const LIMIT: usize = 32;
const MESSAGE_LIMIT: usize = 8;

// Only host-supervisor stage labels reach the UI. Keep the single current
// stage for existing CLI/SDK consumers, plus both branches for observers.
#[derive(Default)]
pub(crate) struct Phases {
    current: String,
    lean: Option<String>,
    native: Option<String>,
    reused: bool,
}

impl Phases {
    pub fn update(&mut self, stage: &str) -> bool {
        match stage {
            "goal_wait" | "goal_reused" | "challenge" | "solution" | "kernel" | "lean_done"
            | "lean_cached" => {
                self.lean = Some(stage.into());
                self.reused |= stage == "goal_reused";
            }
            "native_compile" | "native_run" | "native_done" | "native_cached" => {
                self.native = Some(stage.into());
            }
            "pinning" | "solving" | "proving" | "finalizing" => {}
            _ => return false,
        }
        let current = match stage {
            "lean_done" | "lean_cached"
                if matches!(
                    self.native.as_deref(),
                    Some("native_compile" | "native_run")
                ) =>
            {
                self.native.as_deref().unwrap()
            }
            "native_done" | "native_cached" => self
                .lean
                .as_deref()
                .filter(|s| !matches!(*s, "lean_done" | "lean_cached"))
                .unwrap_or(stage),
            _ => stage,
        };
        self.current = current.into();
        true
    }

    pub fn project(&self, row: &mut Value) {
        row["stage"] = json!(if self.current.is_empty() {
            "queued"
        } else {
            self.current.as_str()
        });
        if let Some(v) = &self.lean {
            row["lean_stage"] = json!(v);
        }
        if let Some(v) = &self.native {
            row["native_stage"] = json!(v);
        }
        if self.reused {
            row["goal_reused"] = json!(true);
        }
    }
}

pub fn verification_stage(row: &Value, zh: bool) -> String {
    let stage = row["stage"].as_str().unwrap_or_default();
    if !matches!(stage, "paused" | "solving" | "finalizing")
        && let (Some(l), Some(n)) = (row["lean_stage"].as_str(), row["native_stage"].as_str())
    {
        return format!("{} · {}", phase_label(l, zh), phase_label(n, zh));
    }
    phase_label(stage, zh).into()
}

fn phase_label(stage: &str, zh: bool) -> &'static str {
    let (cn, en) = match stage {
        "queued" => ("等待同一证明的核验", "Waiting for matching proof"),
        "pinning" => ("核对原模型和授权", "Checking model and policy"),
        "goal_wait" => ("等待目标预热", "Waiting for goal warmup"),
        "goal_reused" => ("已复用目标规格", "Reused compiled goal"),
        "lean_done" => ("Lean 证明检查通过", "Lean check passed"),
        "lean_cached" => ("已复用 Lean 证明", "Reused checked theorem"),
        "native_done" => ("Native 判定通过", "Native checks passed"),
        "native_cached" => ("已复用 Native 判定", "Reused native checks"),
        "challenge" => ("编译目标规格", "Compiling specification"),
        "solution" => ("编译 Lean 证明", "Compiling Lean proof"),
        "kernel" => ("Lean 内核复核", "Checking Lean kernel"),
        "native_compile" => ("编译 Native 计算", "Compiling native code"),
        "native_run" => ("执行 Native 计算", "Running native code"),
        "solving" => ("核对求解事实", "Checking solver facts"),
        "paused" => ("核验已暂停", "Verification paused"),
        "finalizing" => ("核对回执", "Checking receipt"),
        _ => ("核验证明", "Verifying proof"),
    };
    if zh { cn } else { en }
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct ProofMessage {
    pub elapsed_ms: u64,
    pub text: String,
}

impl ProofMessage {
    /// A hint for highlighting explicit corrections. All messages, including
    /// unfamiliar phrasings, reach Observer. This never changes a claim.
    pub fn questions_adaptive(&self) -> bool {
        Self::mentions_review(&self.text)
    }

    pub fn mentions_review(text: &str) -> bool {
        let s = text.to_ascii_lowercase();
        s.contains("adaptive")
            && [
                "漏掉",
                "漏了",
                "漏算",
                "漏计",
                "未计入",
                "未包含",
                "遗漏",
                "忽略了",
                "算错",
                "有误",
                "推导错误",
                "计算错误",
                "未考虑",
                "没有考虑",
                "不充分",
                "不成立",
                "有漏洞",
                "有缺口",
                "有问题",
                "不足以",
                "不能推出",
                "无法推出",
                "未覆盖",
                "missed ",
                "misses ",
                "missing ",
                "overlooks ",
                "omits ",
                "overlooked ",
                "left out ",
                "failed to account for",
                "does not hold",
                "omitted ",
                "incorrect",
                "is invalid",
                "is flawed",
                "gap in ",
                "does not imply",
                "does not cover",
                "is insufficient",
            ]
            .iter()
            .any(|phrase| s.contains(phrase))
    }
}

#[derive(Default)]
pub struct Updates {
    count: u64,
    recent: VecDeque<Value>,
    pub(crate) last_candidate: Option<Option<String>>,
    // An explanation of a change of plan must survive bursts of draft checks
    // and long tool outputs in the file-based research log.
    message_count: u64,
    messages: VecDeque<ProofMessage>,
    // Keep only the IDs of Controller-issued goals beyond the lossy window.
    // Independent attempts have private journal keys in the same numeric space.
    issued: BTreeSet<u64>,
}

impl Updates {
    pub fn issued_id(&self, id: u64) -> Option<u64> {
        self.issued.get(&id).copied()
    }

    pub(crate) fn messages_since(&self, cursor: &mut u64) -> Vec<ProofMessage> {
        let pending = self.message_count.saturating_sub(*cursor) as usize;
        *cursor = self.message_count;
        self.messages
            .iter()
            .skip(self.messages.len().saturating_sub(pending))
            .cloned()
            .collect()
    }

    pub fn since(&self, cursor: &mut u64) -> Vec<Value> {
        let pending = self.count.saturating_sub(*cursor) as usize;
        *cursor = self.count;
        let mut batch = Vec::new();
        if pending > LIMIT {
            batch.push(json!({"type":"updates_skipped","count":pending-LIMIT}));
        }
        batch.extend(
            self.recent
                .iter()
                .skip(self.recent.len().saturating_sub(pending))
                .cloned(),
        );
        batch
    }
}

#[derive(Clone, Default)]
pub struct Publisher(watch::Sender<Updates>);

impl Publisher {
    pub fn subscribe(&self) -> watch::Receiver<Updates> {
        self.0.subscribe()
    }

    fn send(&self, elapsed: u64, mut update: Value, issued: Option<u64>) {
        update["elapsed_ms"] = json!(elapsed);
        self.0.send_modify(|updates| {
            if let Some(id) = issued {
                updates.issued.insert(id);
            }
            if update["type"] == "proof_candidate" {
                updates.last_candidate = Some(update["requested"].as_str().map(str::to_owned));
            }
            updates.count += 1;
            if updates.recent.len() == LIMIT {
                updates.recent.pop_front();
            }
            updates.recent.push_back(update);
        });
    }

    /// Accept only completed messages from the public research projection.
    /// Do not forward tool output, partial deltas or private RPC fields.
    pub(crate) fn research(&self, elapsed_ms: u64, row: &Value) {
        if self.0.receiver_count() == 0
            || row["type"] != "item/completed"
            || row["kind"] != "agentMessage"
        {
            return;
        }
        let Some(text) = row["text"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        self.0.send_modify(|updates| {
            updates.message_count += 1;
            if updates.messages.len() == MESSAGE_LIMIT {
                updates.messages.pop_front();
            }
            updates.messages.push_back(ProofMessage {
                elapsed_ms,
                text: text.to_owned(),
            });
        });
    }

    pub fn verification(
        &self,
        elapsed: u64,
        attempt: &str,
        phases: &Phases,
        paused: bool,
        wall_ms: u64,
    ) {
        if self.0.receiver_count() > 0 {
            let mut row = json!({"type":"verification_progress","attempt_id":attempt,"verification_ms":wall_ms});
            phases.project(&mut row);
            if paused {
                row["stage"] = json!("paused");
            }
            self.send(elapsed, row, None);
        }
    }

    pub fn candidate(
        &self,
        elapsed: u64,
        requested: Option<&str>,
        assessment: Option<&rift_core::controller::Candidate>,
    ) {
        if self.0.receiver_count() > 0 {
            self.send(
                elapsed,
                json!({"type":"proof_candidate","requested":requested,"assessment":assessment}),
                None,
            );
        }
    }

    pub fn draft(&self, elapsed: u64, result: &Value) {
        if self.0.receiver_count() > 0 {
            let mut update = json!({"type":"draft","attempt_id":result["attempt_id"],
                "operation":result["operation"],"status":result["status"],
                "theorem_hit":result["theorem_hit"],"fact_hits":result["fact_hits"],
                "solver_run_us":result["solver_run_us"]});
            if result["operation"] == "check_lean" && result["status"] == "rejected" {
                update["code"] = result["code"].clone();
                if result["lean_error"].is_object() {
                    update["lean_error"] = result["lean_error"].clone();
                }
            }
            if result["operation"] == "prefetch" {
                for key in ["fact_count", "code"] {
                    if !result[key].is_null() {
                        update[key] = result[key].clone();
                    }
                }
            }
            self.send(elapsed, update, None);
        }
    }

    pub(super) fn project(&self, event: &Event, accepted: bool) -> Option<Value> {
        if self.0.receiver_count() == 0 {
            return None;
        }
        match event {
            Event::ProofStarted { .. } => Some(json!({"type":"proof_started"})),
            Event::ProofExited { detail } => {
                Some(json!({"type":"proof_exited","error":detail.is_some()}))
            }
            Event::ProofOffered {
                attempt_id,
                requested,
                ..
            } if accepted => Some(
                json!({"type":"proof_submitted","attempt_id":attempt_id,"requested":requested,"independent":true}),
            ),
            Event::ProofSubmitted { attempt } if accepted => {
                Some(json!({"type":"proof_submitted","goal":attempt.goal,"attempt_id":attempt.id}))
            }
            Event::ProofChecked {
                attempt,
                receipt,
                diagnostic,
            } => {
                let mut row = json!({"type":"proof_checked","attempt_id":attempt.id,"verified":receipt.is_some()});
                if diagnostic
                    .as_deref()
                    .is_some_and(|s| s.starts_with("INCUMBENT_CONFLICT:"))
                {
                    row["code"] = json!("INCUMBENT_CONFLICT");
                }
                if diagnostic.as_deref() == Some("verification cancelled or client disconnected") {
                    row["cancelled"] = json!(true);
                }
                if let Some(id) = self.0.borrow().issued_id(attempt.goal) {
                    row["goal"] = json!(id);
                } else {
                    row["independent"] = json!(true);
                }
                if let Some(r) = receipt {
                    row["level"] = json!(r.level);
                    for k in ["theorem_hit", "fact_hits", "solver_run_us"] {
                        row[k] = r.dependencies[k].clone();
                    }
                }
                Some(row)
            }
            Event::RefutationSubmitted { claim_id, .. } => {
                Some(json!({"type":"refutation_submitted","claim_id":claim_id}))
            }
            _ => None,
        }
    }

    pub(super) fn controller(&self, elapsed: u64, update: Option<Value>, effects: &[Effect]) {
        if self.0.receiver_count() == 0 {
            return;
        }
        if let Some(row) = update {
            self.send(elapsed, row, None);
        }
        for effect in effects {
            let issued = match effect {
                Effect::ProofGoalIssued { goal } => Some(goal.id),
                Effect::ProofGoalInvalidated { .. } | Effect::ClaimRefuted { .. } => None,
                _ => continue,
            };
            self.send(elapsed, json!(effect), issued);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rift_core::{ArtifactId, ClaimId, proof::Attempt};

    #[test]
    fn completed_notes_survive_tool_and_draft_bursts_for_both_readers() {
        let feed = Publisher::default();
        let mut observer = feed.subscribe();
        let mut ui = feed.subscribe();
        for (method, kind) in [
            ("item/started", "agentMessage"),
            ("item/completed", "reasoning"),
            ("item/completed", "commandExecution"),
        ] {
            feed.research(1, &json!({"type":method,"kind":kind,"text":"private"}));
        }
        assert!(!observer.has_changed().unwrap());
        feed.research(42, &json!({"type":"item/completed","kind":"agentMessage","text":"Adaptive overlooked rectangle 16.","extra":"private"}));
        assert!(observer.has_changed().unwrap());
        for i in 0..LIMIT + 2 {
            feed.research(44,&json!({"type":"item/completed","kind":"commandExecution","aggregatedOutput":"a".repeat(4096)}));
            feed.draft(
                45 + i as u64,
                &json!({"operation":"check_lean","status":"checked"}),
            );
        }
        for reader in [&mut ui, &mut observer] {
            let mut cursor = 0;
            let batch = reader.borrow_and_update().messages_since(&mut cursor);
            assert_eq!(batch.len(), 1);
            assert_eq!(batch[0].elapsed_ms, 42);
            assert!(batch[0].questions_adaptive());
            assert!(!json!(batch).to_string().contains("private"));
            assert!(reader.borrow().messages_since(&mut cursor).is_empty());
        }
        for i in 0..MESSAGE_LIMIT + 2 {
            feed.research(i as u64,&json!({"type":"item/completed","kind":"agentMessage","text":"Checking Adaptive's idea."}));
        }
        let recent = observer.borrow().messages_since(&mut 0);
        assert_eq!(recent.len(), MESSAGE_LIMIT);
        assert!(!recent.iter().any(ProofMessage::questions_adaptive));
    }

    #[test]
    fn only_accepted_submissions_and_results_reach_observer_without_feedback() {
        let feed = Publisher::default();
        let mut reader = feed.subscribe();
        let mut cursor = 0;
        let attempt = Attempt {
            goal: 1,
            id: "A1".into(),
            snapshot: ArtifactId::of(b"draft"),
        };
        let submission = Event::ProofSubmitted {
            attempt: attempt.clone(),
        };
        assert!(feed.project(&submission, false).is_none());
        let report = Event::ObserverReport {
            text: "comment".into(),
            source: "observer".into(),
        };
        feed.controller(1, feed.project(&report, true), &[]);
        assert!(!reader.has_changed().unwrap());
        let goal = rift_core::proof::ProofGoal {
            session_id: rift_core::SessionId(uuid::Uuid::new_v4()),
            policy_id: None,
            id: 1,
            model_id: rift_core::ModelId::of(b"fixture"),
            issued_seq: rift_core::EventId(196),
            trigger: ClaimId(195),
            anchor: Some(ClaimId(1)),
            requested: Some("1471".into()),
        };
        feed.controller(1, None, &[Effect::ProofGoalIssued { goal }]);
        for i in 0..LIMIT {
            feed.draft(i as u64, &json!({"operation":"check_lean"}));
        }
        reader.borrow_and_update().since(&mut cursor);
        assert_eq!(reader.borrow().issued_id(1), Some(1));
        assert_eq!(reader.borrow().issued_id(224), None);
        let independent = Event::ProofChecked {
            attempt: Attempt {
                goal: 224,
                id: "A2".into(),
                ..attempt.clone()
            },
            receipt: None,
            diagnostic: None,
        };
        let row = feed.project(&independent, true).unwrap();
        assert_eq!(row["independent"], true);
        assert!(row.get("goal").is_none());
        feed.controller(2, feed.project(&submission, true), &[]);
        let failed = Event::ProofChecked {
            attempt,
            receipt: None,
            diagnostic: Some("private log".into()),
        };
        feed.controller(3, feed.project(&failed, true), &[]);
        let events = reader.borrow_and_update().since(&mut cursor);
        assert_eq!(events[0]["type"], "proof_submitted");
        assert_eq!(events[1]["type"], "proof_checked");
        assert_eq!(events[1]["verified"], false);
        assert_eq!(events[1]["goal"], 1);
        assert!(events[1].get("diagnostic").is_none());
        assert!(reader.borrow().since(&mut cursor).is_empty());
        feed.controller(
            4,
            None,
            &[Effect::ProofGoalInvalidated {
                goal: 1,
                witness: ClaimId(9),
            }],
        );
        assert_eq!(
            reader.borrow().since(&mut cursor)[0]["type"],
            "proof_goal_invalidated"
        );
    }

    #[test]
    fn verification_progress_preserves_attempt_and_stage_across_pause() {
        let feed = Publisher::default();
        let reader = feed.subscribe();
        let mut cursor = 0;
        let mut phases = Phases::default();
        assert!(phases.update("goal_wait"));
        assert!(phases.update("native_compile"));
        assert!(phases.update("goal_reused"));
        assert!(phases.update("solution"));
        assert!(phases.update("native_run"));
        for (i, paused) in [false, true, false].into_iter().enumerate() {
            feed.verification(500 + i as u64, "A1", &phases, paused, 100 + i as u64);
            let rows = reader.borrow().since(&mut cursor);
            let row = &rows[0];
            assert_eq!(row["attempt_id"], "A1");
            assert_eq!(row["verification_ms"], 100 + i);
            assert_eq!(row["goal_reused"], true);
            assert_eq!(
                verification_stage(row, true),
                if paused {
                    "核验已暂停"
                } else {
                    "编译 Lean 证明 · 执行 Native 计算"
                }
            );
        }
        assert!(phases.update("lean_done"));
        assert!(!phases.update("bogus stage from a proof"));
        let mut row = json!({});
        phases.project(&mut row);
        assert_eq!(row["stage"], "native_run");
        assert_eq!(
            verification_stage(&row, false),
            "Lean check passed · Running native code"
        );
        let mut other = Phases::default();
        other.update("kernel");
        other.update("native_cached");
        other.project(&mut row);
        assert_eq!(row["stage"], "kernel");
        assert_eq!(
            verification_stage(&row, true),
            "Lean 内核复核 · 已复用 Native 判定"
        );
    }

    #[test]
    fn prefetch_projection_exposes_only_counts_and_error_codes() {
        let feed = Publisher::default();
        let reader = feed.subscribe();
        feed.draft(
            42,
            &json!({"attempt_id":"D1", "operation":"prefetch", "status":"resolved",
            "fact_count":7,"fact_hits":7,"solver_run_us":0,"uses":[{"secret":true}]}),
        );
        feed.draft(
            43,
            &json!({"attempt_id":"D2", "operation":"prefetch", "status":"unverified",
            "code":"MISSING_FACT","diagnostic":"private"}),
        );
        let mut cursor = 0;
        let events = reader.borrow().since(&mut cursor);
        assert_eq!(events[0]["fact_count"], 7);
        assert_eq!(events[0]["fact_hits"], 7);
        assert_eq!(events[1]["code"], "MISSING_FACT");
        assert!(events[0].get("uses").is_none() && events[1].get("diagnostic").is_none());
    }

    #[test]
    fn burst_keeps_recent_draft_results_and_reports_skipped_count() {
        let feed = Publisher::default();
        let reader = feed.subscribe();
        for i in 0..LIMIT + 2 {
            feed.draft(i as u64,&json!({"attempt_id":format!("D{i}"), "operation":"verify", "status":"accepted",
                "theorem_hit":true,"fact_hits":1,"solver_run_us":0,"diagnostic":"private","uses":[{}]}));
        }
        let mut cursor = 0;
        let events = reader.borrow().since(&mut cursor);
        assert_eq!(events.len(), LIMIT + 1);
        assert_eq!(events[0]["count"], 2);
        assert_eq!(
            events[1],
            json!({"type":"draft","attempt_id":"D2","operation":"verify","status":"accepted",
            "theorem_hit":true,"fact_hits":1,"solver_run_us":0,"elapsed_ms":2})
        );
        assert!(reader.borrow().since(&mut cursor).is_empty());
    }
}
