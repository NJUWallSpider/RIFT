//! Decision status and supporting evidence.
use super::{Ctx, format, streams};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
};
use rift_core::{
    bounds::ObjectiveSense,
    claim::TrustLevel,
    event::BindingStatus,
    proof::{GoalKind, ProofStatus},
};

fn binding(cx: &Ctx<'_>) -> (&'static str, Color) {
    let p = cx.p;
    let Some(binding) = &cx.state.binding else {
        return (cx.t("not submitted", "尚未提交"), p.muted);
    };
    let color = match binding.status {
        BindingStatus::Checking => p.binding,
        BindingStatus::Passed => p.ok,
        BindingStatus::Failed | BindingStatus::Interrupted => p.warning,
    };
    (cx.app.lang.binding(binding.status), color)
}

fn proof_status(cx: &Ctx<'_>) -> (&'static str, Color) {
    let p = cx.p;
    if cx.state.no_verify {
        return (cx.t("Proofs off", "证明已关闭"), p.warning);
    }
    let status = cx.state.proof.status;
    let accepted = cx.state.proof_finished_ms.is_some();
    let color = match status {
        ProofStatus::Idle => p.muted,
        ProofStatus::Preparing | ProofStatus::Replaying => p.binding,
        ProofStatus::AwaitingProof | ProofStatus::Rejected | ProofStatus::Interrupted => p.warning,
        ProofStatus::Verified if accepted => p.ok,
        ProofStatus::Verified => {
            return (
                cx.t("Check passed · decision pending", "已核验 · 等待终止判定"),
                p.binding,
            );
        }
    };
    (cx.app.lang.proof(status, accepted), color)
}

pub(super) fn goal(cx: &Ctx<'_>) -> Option<String> {
    let goal = cx.state.proof.goal.as_ref()?;
    Some(match goal.kind {
        GoalKind::LowerBound => {
            let sign = if cx.state.objective_sense == ObjectiveSense::Minimize {
                "≥"
            } else {
                "≤"
            };
            let value = goal
                .dual
                .map(|v| format::value(v.get()))
                .unwrap_or_else(|| "—".into());
            format!("{} {sign} {value}", super::rift::bound_name(cx))
        }
        GoalKind::Infeasible => cx.t("infeasibility", "不可行").into(),
        GoalKind::Unbounded => cx.t("unboundedness", "无界").into(),
    })
}

pub(super) fn decision(cx: &Ctx<'_>) -> (&'static str, Color) {
    if let Some(stop) = &cx.state.termination {
        return match stop.trust {
            Some(TrustLevel::LeanReplayed) => (
                cx.t("Adaptive · proof accepted", "自适应 · 证明已验收"),
                cx.p.ok,
            ),
            Some(TrustLevel::SolverReported) => (
                cx.t("Baseline · solver result", "基线 · 求解器结论"),
                cx.p.dual,
            ),
            Some(TrustLevel::AgentReported) => (
                cx.t("Agent report · no proof", "Agent 报告 · 无证明"),
                cx.p.warning,
            ),
            Some(TrustLevel::MiplibVerified) => {
                (cx.t("Candidate checked", "候选解已检查"), cx.p.foreground)
            }
            None => super::header::status(cx),
        };
    }
    if cx.state.proof.status == ProofStatus::Idle && !cx.state.no_verify {
        if cx.state.adaptive.dual.is_some() || cx.state.adaptive.conclusion.is_some() {
            return (cx.t("Provisional claim", "暂定结论"), cx.p.warning);
        }
        if let Some(b) = &cx.state.binding {
            let label = match b.status {
                BindingStatus::Checking => cx.t("Checking model", "正在核对模型"),
                BindingStatus::Passed => cx.t("Model matched", "模型绑定一致"),
                BindingStatus::Failed => cx.t("Binding failed", "模型绑定未通过"),
                BindingStatus::Interrupted => cx.t("Binding interrupted", "模型绑定中断"),
            };
            return (label, binding(cx).1);
        }
    }
    proof_status(cx)
}

pub fn draw(f: &mut Frame<'_>, a: Rect, cx: &Ctx<'_>) {
    let s = cx.state;
    let p = cx.p;
    let mut lines = Vec::new();
    let mut item = |name: &str, value: String, color| {
        lines.push(Line::from(vec![
            Span::styled(format!(" {name}   "), cx.muted()),
            Span::styled(value, Style::new().fg(color)),
        ]));
    };
    if s.termination.is_some() {
        let (how, color) = decision(cx);
        let status = super::header::status(cx).0;
        let reason = if status == how {
            status.into()
        } else {
            format!("{status} · {how}")
        };
        item(cx.t("Verdict", "判定"), reason, color);
    } else {
        let (status, color) = proof_status(cx);
        item(cx.t("Proof", "证明"), status.into(), color);
    }
    for path in cx.app.feeds.clipped() {
        item(
            cx.t("Clipped · full log", "显示已截断 · 完整日志"),
            path.display().to_string(),
            p.warning,
        );
    }
    if let Some(import) = super::progress::import(cx) {
        item("Mathlib", import, p.warning);
    }
    if let Some(root) = &cx.app.feeds.root
        && (cx.app.feeds.import.is_some() || root.join("tools/imports.log").is_file())
    {
        item(
            cx.t("Import log", "补编日志"),
            root.join("tools/imports.log").display().to_string(),
            p.muted,
        );
    }
    if let Some(inc) = s.effective.primal {
        item(
            cx.t("Feasible objective", "可行解目标值"),
            format!(
                "{}  ·  {}  ·  {}",
                inc.bound.value.get(),
                cx.app.lang.lane(inc.bound.source),
                cx.t("MIPLIB tolerances", "MIPLIB 数值容差")
            ),
            p.foreground,
        );
    }
    if let Some(b) = cx.bounds.dual {
        item(
            super::rift::bound_name(cx),
            format!("{} · {}", b.value.get(), cx.app.lang.trust(b.trust)),
            p.dual,
        );
    }
    if let Some(b) = s.adaptive.dual {
        item(
            cx.t("Agent report", "Agent 报告"),
            b.value.get().to_string(),
            p.rift,
        );
    }
    if !s.no_verify {
        let (binding_status, color) = binding(cx);
        let details = s.binding.as_ref().map_or_else(
            || binding_status.to_string(),
            |b| format!("#{}  {}", b.revision, binding_status),
        );
        item(cx.t("Model binding", "模型绑定"), details, color);
        if let Some(b) = &s.binding {
            item(cx.t("Module", "模块"), b.module.clone(), p.foreground);
            item(
                cx.t("Declaration", "声明"),
                b.declaration.clone(),
                p.foreground,
            );
        }
        if let Some(b) = &s.binding
            && !b.detail.is_empty()
        {
            item(
                cx.t("Diagnostic", "诊断"),
                super::super::feed::first_line(&b.detail, 240),
                p.muted,
            );
        }
        if let Some(g) = &s.proof.goal {
            item(
                cx.t("Controller goal", "控制器目标"),
                format!("G{}  ·  {}", g.goal_id, goal(cx).unwrap_or_default()),
                p.foreground,
            );
            if let Some(q) = &g.target {
                item(
                    cx.t("Exact target (min)", "精确目标（最小化）"),
                    q.clone(),
                    p.foreground,
                );
            }
            item(
                cx.t("Theorem", "定理"),
                format!("{}.{}", g.module, g.theorem),
                p.foreground,
            );
            item(
                cx.t("Submissions · all goals", "全部目标提交次数"),
                s.proof.attempts.to_string(),
                p.foreground,
            );
        }
        if let Some(r) = &s.proof.replay {
            item(
                cx.t("Independent check", "独立核验"),
                format!(
                    "{} ms  ·  {} {} ms  ·  {} {} ms",
                    r.total_ms,
                    cx.t("kernel", "内核"),
                    r.kernel_ms,
                    cx.t("audit", "审查"),
                    r.audit_ms
                ),
                p.foreground,
            );
            item(
                cx.t("Native computation axioms", "原生计算公理"),
                r.native_axiom_count.to_string(),
                p.foreground,
            );
            item(
                cx.t("Managed solver premises", "受管求解器前提"),
                r.solver_premise_count.to_string(),
                p.foreground,
            );
            for dep in &r.solver_dependencies {
                item(
                    &dep.solver,
                    format!(
                        "{}  ·  {}  ·  {}",
                        dep.solver_version, dep.native_status, dep.request_id
                    ),
                    p.dual,
                );
            }
        }
        if let Some(err) = &s.proof.last_error {
            item(
                cx.t("Last error", "最近错误"),
                super::super::feed::first_line(err, 400),
                p.warning,
            );
        }
    } else {
        item(
            cx.t("Policy", "策略"),
            cx.t(
                "MIPLIB checks candidates. Agent claims can stop this run without a proof.",
                "MIPLIB 仍检查候选解。Agent 报告可直接支持终止。",
            )
            .into(),
            p.warning,
        );
    }
    if let Some(t) = &s.termination {
        item(
            cx.t("Decision time", "终止时间"),
            format!("{:.3} s", t.elapsed_ms as f64 / 1000.),
            p.foreground,
        );
        if let Some(trust) = t.trust {
            item(
                cx.t("Trust source", "信任来源"),
                cx.app.lang.trust(trust).into(),
                p.foreground,
            );
        }
        let ids = t
            .supporting_claims
            .iter()
            .map(|id| format!("#{}", id.0))
            .collect::<Vec<_>>()
            .join("  ");
        if !ids.is_empty() {
            item(cx.t("Supporting claims", "支持结论"), ids, p.foreground);
        }
        if let Some(detail) = &t.detail {
            item(
                cx.t("Detail", "详情"),
                super::super::feed::first_line(detail, 300),
                p.muted,
            );
        }
    }
    item(
        cx.t("Reported tokens", "已报告 Token"),
        format!(
            "Adaptive {} · Observer {}",
            cx.app.lang.usage(s.statistics.adaptive_tokens, Some(true)),
            cx.app
                .lang
                .usage(s.statistics.observer_tokens, Some(cx.app.info.observer))
        ),
        p.muted,
    );
    if let Some(root) = &cx.app.feeds.root {
        if cx.app.interaction == super::Interaction::Saved {
            item(
                cx.t("Saved result", "已保存结果"),
                root.join("result.json").display().to_string(),
                p.ok,
            );
        }
        item(
            cx.t("Run directory", "运行目录"),
            root.display().to_string(),
            p.foreground,
        );
    }
    streams::details(f, a, cx, cx.t("Verification", "核验详情"), lines);
}
