//! One-line decision status and the evidence behind it.
use super::{Ctx, format, streams};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rift_core::{
    bounds::ObjectiveSense,
    claim::TrustLevel,
    event::BindingStatus,
    proof::{GoalKind, ProofStatus},
};

fn binding(cx: &Ctx<'_>) -> (&'static str, Color) {
    let p = cx.p;
    match cx.state.binding.as_ref().map(|b| b.status) {
        None => (cx.t("not submitted", "尚未提交"), p.muted),
        Some(BindingStatus::Checking) => (cx.t("checking", "核对中"), p.binding),
        Some(BindingStatus::Passed) => (cx.t("matched", "一致"), p.ok),
        Some(BindingStatus::Failed) => (cx.t("failed", "未通过"), p.warning),
        Some(BindingStatus::Interrupted) => (cx.t("interrupted", "已中断"), p.warning),
    }
}

fn proof_status(cx: &Ctx<'_>) -> (&'static str, Color) {
    let p = cx.p;
    if cx.state.no_verify {
        return (cx.t("Proofs off", "证明已关闭"), p.warning);
    }
    match cx.state.proof.status {
        ProofStatus::Idle => (cx.t("No proof goal", "尚无证明目标"), p.muted),
        ProofStatus::Preparing => (cx.t("Preparing goal", "生成证明目标"), p.binding),
        ProofStatus::AwaitingProof => (cx.t("Awaiting proof", "等待证明"), p.warning),
        ProofStatus::Replaying => (cx.t("Checking proof", "核验证明中"), p.binding),
        ProofStatus::Rejected => (cx.t("Proof rejected", "证明被拒绝"), p.warning),
        ProofStatus::Verified if cx.state.proof_finished_ms.is_some() => {
            (cx.t("Proof accepted", "证明已验收"), p.ok)
        }
        ProofStatus::Verified => (
            cx.t("Check passed · decision pending", "已核验 · 等待终止判定"),
            p.binding,
        ),
        ProofStatus::Interrupted => (cx.t("Check interrupted", "核验中断"), p.warning),
    }
}

fn goal(cx: &Ctx<'_>) -> Option<String> {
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
            format!("{} {sign} {value}", cx.t("bound", "界"))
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
        let (label, color) = binding(cx);
        if cx.state.binding.is_some() {
            return (label, color);
        }
    }
    proof_status(cx)
}

pub fn summary(f: &mut Frame<'_>, a: Rect, cx: &Ctx<'_>) {
    let (status, color) = decision(cx);
    let name = if cx.state.termination.is_some() {
        cx.t("Decision", "终止依据")
    } else if !cx.state.no_verify
        && cx.state.binding.is_some()
        && cx.state.proof.status == ProofStatus::Idle
        && cx.state.adaptive.dual.is_none()
        && cx.state.adaptive.conclusion.is_none()
    {
        cx.t("Binding", "绑定")
    } else {
        cx.t("Status", "状态")
    };
    let mut spans = vec![
        Span::styled(format!("{name}  "), cx.label()),
        Span::styled(status, Style::new().fg(color).add_modifier(Modifier::BOLD)),
    ];
    if !cx.state.no_verify {
        let info = if let Some(stop) = &cx.state.termination {
            if stop.trust == Some(TrustLevel::LeanReplayed) {
                cx.state.proof.replay.as_ref().map(|r| {
                    format!(
                        "{} {} ms",
                        cx.t("Independent check", "独立核验"),
                        r.total_ms
                    )
                })
            } else {
                None
            }
        } else if let Some(error) = &cx.state.proof.last_error {
            Some(super::super::feed::first_line(error, 110))
        } else {
            goal(cx).or_else(|| {
                cx.state
                    .binding
                    .as_ref()
                    .map(|b| format!("#{}  {}", b.revision, b.declaration))
            })
        };
        if let Some(s) = info {
            spans.push(Span::styled(format!("  ·  {s}"), cx.fg()))
        }
    } else {
        spans.push(Span::styled(
            cx.t(
                "  ·  MIPLIB candidate checks on",
                "  ·  MIPLIB 候选解检查开启",
            ),
            cx.muted(),
        ));
    }
    let right = Line::styled(
        cx.t(" 5 Details ", " 5 详情 "),
        Style::new().bg(cx.p.surface).fg(cx.p.binding),
    );
    let mut line = Line::from(spans);
    if line.width() + right.width() + 2 <= a.width as usize {
        f.render_widget(Paragraph::new(right.right_aligned()), a);
    } else if line.width() > a.width as usize {
        line.spans.truncate(2);
    }
    f.render_widget(Paragraph::new(line), a)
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
    let (status, c) = proof_status(cx);
    item(cx.t("Proof", "证明"), status.into(), c);
    if let Some(inc) = s.effective.primal {
        item(
            cx.t("Feasible objective", "可行解目标值"),
            format!(
                "{}  ·  {}  ·  {}",
                format::value(inc.bound.value.get()),
                cx.app.lang.lane(inc.bound.source),
                cx.t("MIPLIB tolerances", "MIPLIB 数值容差")
            ),
            p.foreground,
        );
    }
    if let Some(b) = s.adaptive.dual {
        item(
            cx.t("Agent report", "Agent 报告"),
            format::value(b.value.get()),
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
                cx.t("Proof submissions", "证明提交次数"),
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
        let (how, color) = decision(cx);
        item(
            cx.t("Decision", "终止依据"),
            format!(
                "{}  ·  {how}  ·  {:.3} s",
                super::header::status(cx).0,
                t.elapsed_ms as f64 / 1000.
            ),
            color,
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
    streams::details(f, a, cx, cx.t("Verification", "核验详情"), lines);
}
