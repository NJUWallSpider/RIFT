use rift_core::{
    claim::TrustLevel,
    event::{BindingStatus, Lane},
    proof::ProofStatus,
    state::{LaneStatus, SessionPhase, TerminationReason},
};

/// Interface language for the terminal display. Observer reports follow the same setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Zh,
}

impl Lang {
    pub fn from_setting(setting: &str) -> Self {
        if crate::agent::observer::is_chinese(&crate::agent::observer::language(setting)) {
            Self::Zh
        } else {
            Self::En
        }
    }

    pub fn pick(self, en: &'static str, zh: &'static str) -> &'static str {
        match self {
            Self::En => en,
            Self::Zh => zh,
        }
    }

    /// Archived zero counters do not distinguish missing measurements from no usage.
    pub fn usage(self, count: u64, enabled: Option<bool>) -> String {
        if count > 0 {
            count.to_string()
        } else if enabled == Some(false) {
            self.pick("off", "关闭").into()
        } else {
            self.pick("unknown", "未知").into()
        }
    }

    pub fn lane(self, lane: Lane) -> &'static str {
        match lane {
            Lane::Baseline => self.pick("Baseline", "基线"),
            Lane::Adaptive => self.pick("Adaptive", "自适应"),
        }
    }

    pub fn lane_status(self, status: LaneStatus) -> &'static str {
        match status {
            LaneStatus::Disabled => self.pick("disabled", "已关闭"),
            LaneStatus::Starting => self.pick("starting", "启动中"),
            LaneStatus::Running => self.pick("running", "运行中"),
            LaneStatus::Completed => self.pick("completed", "已完成"),
            LaneStatus::Failed => self.pick("failed", "失败"),
            LaneStatus::Cancelled => self.pick("stopped", "已停止"),
            LaneStatus::ResourceLimited => self.pick("resource limited", "资源受限"),
        }
    }

    pub fn phase(self, phase: SessionPhase) -> &'static str {
        match phase {
            SessionPhase::Preparing => self.pick("PREPARING", "准备中"),
            SessionPhase::Running => self.pick("RUNNING", "求解中"),
            SessionPhase::Finalizing => self.pick("FINALIZING", "收尾中"),
            SessionPhase::Finished => self.pick("FINISHED", "已结束"),
        }
    }

    pub fn binding(self, status: BindingStatus) -> &'static str {
        match status {
            BindingStatus::Checking => self.pick("checking", "核对中"),
            BindingStatus::Passed => self.pick("matched", "一致"),
            BindingStatus::Failed => self.pick("failed", "未通过"),
            BindingStatus::Interrupted => self.pick("interrupted", "已中断"),
        }
    }

    pub fn proof(self, status: ProofStatus, accepted: bool) -> &'static str {
        match status {
            ProofStatus::Idle => self.pick("No proof goal", "尚无证明目标"),
            ProofStatus::Preparing => self.pick("Preparing goal", "生成证明目标"),
            ProofStatus::AwaitingProof => self.pick("Awaiting proof", "等待证明"),
            ProofStatus::Replaying => self.pick("Checking proof", "核验证明中"),
            ProofStatus::Rejected => self.pick("Proof rejected", "证明被拒绝"),
            ProofStatus::Verified if accepted => self.pick("Proof accepted", "证明已验收"),
            ProofStatus::Verified => self.pick("Check passed", "核验通过"),
            ProofStatus::Interrupted => self.pick("Check interrupted", "核验中断"),
        }
    }

    pub fn reason(self, reason: TerminationReason) -> &'static str {
        match reason {
            TerminationReason::Optimal => self.pick("OPTIMAL", "最优"),
            TerminationReason::Infeasible => self.pick("INFEASIBLE", "不可行"),
            TerminationReason::Unbounded => self.pick("UNBOUNDED", "无界"),
            TerminationReason::TimeLimit => self.pick("TIME LIMIT", "时间耗尽"),
            TerminationReason::ResourceLimit => self.pick("RESOURCE LIMIT", "资源耗尽"),
            TerminationReason::Inconsistent => self.pick("INCONSISTENT", "结论冲突"),
            TerminationReason::Cancelled => self.pick("CANCELLED", "已取消"),
            TerminationReason::Exhausted => self.pick("EXHAUSTED", "路线均已结束"),
            TerminationReason::Error => self.pick("ERROR", "错误"),
        }
    }

    pub fn trust(self, trust: TrustLevel) -> &'static str {
        match trust {
            TrustLevel::MiplibVerified => self.pick("MIPLIB verified", "MIPLIB 已核验"),
            TrustLevel::SolverReported => self.pick("solver reported", "求解器报告"),
            TrustLevel::LeanReplayed => self.pick("Lean replayed", "Lean 已复核"),
            TrustLevel::AgentReported => self.pick("agent reported", "Agent 报告"),
        }
    }

    pub fn ago(self, span: &str) -> String {
        match self {
            Self::En => format!("{span} ago"),
            Self::Zh => format!("{span}前"),
        }
    }

    pub fn views(self) -> [&'static str; 5] {
        match self {
            Self::En => ["Dashboard", "Observer", "Baseline", "Timeline", "Proof"],
            Self::Zh => ["仪表盘", "观察员", "基线", "时间线", "证明"],
        }
    }
}
