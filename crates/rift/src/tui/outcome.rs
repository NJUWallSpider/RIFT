//! Shared text recap for newly saved and archived runs.
use super::{Lang, gap_text};
use rift_core::{
    bounds::ObjectiveSense,
    claim::TrustLevel,
    proof::ProofStatus,
    result::SolveResult,
    state::{LaneStatus, TerminationReason},
};
use std::{
    io::{self, Write},
    path::Path,
};

pub(crate) fn write_outcome(
    mut out: impl Write,
    r: &SolveResult,
    root: &Path,
    lang: Lang,
    observer: Option<bool>,
) -> io::Result<()> {
    let t = |en, zh| lang.pick(en, zh);
    let unknown = t("unknown", "未知");
    let view = r.display_bounds();
    let decision = &r.termination;
    let concluded = matches!(
        decision.reason,
        TerminationReason::Optimal | TerminationReason::Infeasible | TerminationReason::Unbounded
    );
    let qualified = if decision.trust == Some(TrustLevel::AgentReported) {
        t("Unverified Agent report · ", "Agent 未证报告 · ")
    } else {
        ""
    };
    writeln!(
        out,
        "{qualified}{} · {:.3} {}",
        lang.reason(decision.reason),
        r.elapsed_seconds,
        t("s", "秒")
    )?;
    if r.baseline.status == LaneStatus::Disabled {
        writeln!(
            out,
            "--no-baseline · {}",
            t(
                "Adaptive only, Baseline disabled",
                "仅运行自适应路线，基线已关闭"
            )
        )?;
    }
    if r.no_verify {
        writeln!(
            out,
            "--no-verify · {}",
            t(
                "formal verification off, MIPLIB solution checks on",
                "已关闭形式核验，仍用 MIPLIB 检查可行解"
            )
        )?;
    }
    if let Some(p) = view.primal {
        writeln!(
            out,
            "{} {} · {} · {}",
            t("Primal", "最佳可行解"),
            p.value.get(),
            lang.lane(p.source),
            lang.trust(p.trust)
        )?;
    } else if !concluded {
        writeln!(
            out,
            "{}",
            t(
                "No checked feasible solution yet",
                "尚未找到通过检查的可行解"
            )
        )?;
    }
    if view.primal.is_some() || view.dual.is_some() || view.provisional.is_some() {
        let reported = view
            .dual
            .is_some_and(|v| v.trust == TrustLevel::AgentReported);
        let label = if reported {
            t("Unverified Agent report", "未证报告")
        } else {
            match r.objective_sense {
                ObjectiveSense::Minimize => t("Lower bound", "可用下界"),
                ObjectiveSense::Maximize => t("Upper bound", "可用上界"),
            }
        };
        let gap = if reported {
            t("Reported gap", "报告间隙")
        } else {
            t("Gap", "间隙")
        };
        let value = view.dual.map_or_else(
            || unknown.into(),
            |v| {
                format!(
                    "{} · {} · {}",
                    v.value.get(),
                    lang.lane(v.source),
                    lang.trust(v.trust)
                )
            },
        );
        let gap_value = if view.gap == rift_core::bounds::Gap::Unknown {
            unknown.into()
        } else {
            gap_text(view.gap)
        };
        writeln!(out, "{label} {value} · {gap} {gap_value}")?;
    }
    if let Some(report) = view.provisional {
        writeln!(
            out,
            "{} {} · {} {} · {}",
            t("Agent reported", "Agent 报告"),
            report.dual.get(),
            t("Reported gap", "报告间隙"),
            gap_text(report.gap),
            t("unverified", "尚未证明")
        )?;
    }
    if let Some(trust) = decision.trust {
        let code = serde_json::to_value(trust)?;
        writeln!(
            out,
            "{} {} · {}",
            t("Decision", "判停依据"),
            lang.trust(trust),
            code.as_str().unwrap_or_default()
        )?;
    }
    if r.proof.status == ProofStatus::Verified {
        if r.proof_finished_ms.is_some() {
            writeln!(
                out,
                "{}",
                t(
                    "Adaptive proof accepted by independent Lean check",
                    "控制器已采纳通过独立 Lean 核验的证明"
                )
            )?;
        } else {
            writeln!(
                out,
                "{}",
                t(
                    "Proof check passed. The controller did not commit this proof.",
                    "证明核验通过，终止判定未采纳该证明。"
                )
            )?;
        }
        if let Some(replay) = &r.proof.replay {
            writeln!(
                out,
                "{} {} · {} {}",
                t("Native axioms", "原生计算公理"),
                replay.native_axiom_count,
                t("Solver premises", "求解器前提"),
                replay.solver_premise_count
            )?;
        }
    }
    if concluded && [r.baseline.status, r.adaptive.status].contains(&LaneStatus::Cancelled) {
        writeln!(
            out,
            "{}",
            t(
                "Decision reached. Remaining work stopped.",
                "结论已确定，剩余路线已停止。"
            )
        )?;
    }
    if let Some(detail) = &decision.detail {
        writeln!(out, "{} {detail}", t("Detail", "详情"))?;
    }
    writeln!(
        out,
        "{} · Adaptive {} · Observer {}",
        t("Reported tokens", "已报告 Token"),
        lang.usage(r.statistics.adaptive_tokens, Some(true)),
        lang.usage(r.statistics.observer_tokens, observer)
    )?;
    if let Some(path) = &r.solution_artifact {
        writeln!(
            out,
            "{} {}",
            t("Solution", "解文件"),
            root.join(path).display()
        )?;
    }
    writeln!(
        out,
        "{} {}",
        t("Result", "完整结果"),
        root.join("result.json").display()
    )
}
