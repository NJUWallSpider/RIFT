use rift_core::{
    claim::TrustLevel,
    event::Lane,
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

    pub fn lane(self, lane: Lane) -> &'static str {
        match lane {
            Lane::Baseline => self.pick("Baseline", "基线"),
            Lane::Adaptive => self.pick("Adaptive", "自适应"),
        }
    }

    pub fn lane_status(self, status: LaneStatus) -> &'static str {
        match status {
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

    pub fn reason(self, reason: TerminationReason) -> &'static str {
        match reason {
            TerminationReason::Optimal => self.pick("OPTIMAL", "最优"),
            TerminationReason::GapLimit => self.pick("GAP REACHED", "达到差距目标"),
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
            TrustLevel::Kernel => "Lean Kernel",
            TrustLevel::Native => "Lean Native",
            TrustLevel::Solver => "Lean + Solver",
            TrustLevel::AgentReported => self.pick("agent reported", "Agent 报告"),
        }
    }

    pub fn ago(self, span: &str) -> String {
        match self {
            Self::En => format!("{span} ago"),
            Self::Zh => format!("{span}前"),
        }
    }

    pub fn views(self) -> [&'static str; 4] {
        match self {
            Self::En => ["Overview", "Observer", "Baseline", "Timeline"],
            Self::Zh => ["总览", "观察员", "基线", "时间线"],
        }
    }
}
