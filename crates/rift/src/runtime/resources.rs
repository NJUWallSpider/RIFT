use super::process::ManagedProcess;
use anyhow::Result;
use rift_core::SessionId;
use std::{path::PathBuf, sync::Arc};
use tokio::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Baseline,
    Adaptive,
    Observer,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CgroupLimits {
    pub path: PathBuf,
    pub cpuset_cpus_effective: String,
    pub cpu_max: String,
    pub memory_max: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LaneCgroups {
    pub session: CgroupLimits,
    pub baseline: CgroupLimits,
    pub adaptive: CgroupLimits,
}

/// CPU placement and optional shared memory budget for the whole solve.
pub struct Resources {
    #[cfg(target_os = "linux")]
    placement: super::linux::Placement,
}

impl Resources {
    pub fn prepare(id: SessionId, budget: crate::config::ResourceBudget) -> Result<Arc<Self>> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = id;
            anyhow::ensure!(
                budget.memory_limit_mib.is_none(),
                "a memory limit requires Linux with delegated cgroup v2"
            );
        }
        Ok(Arc::new(Self {
            #[cfg(target_os = "linux")]
            placement: super::linux::Placement::new(
                id,
                budget.baseline_threads,
                budget.adaptive_threads,
                budget
                    .memory_limit_mib
                    .map(|mib| u64::from(mib.get()) << 20),
            )?,
        }))
    }

    /// `cgroup`, `affinity` or `none`, recorded in the session manifest.
    pub fn enforcement(&self) -> &'static str {
        #[cfg(target_os = "linux")]
        return self.placement.enforcement();
        #[cfg(not(target_os = "linux"))]
        "none"
    }

    pub fn lane_limits(&self) -> Option<&LaneCgroups> {
        #[cfg(target_os = "linux")]
        return self.placement.lane_limits();
        #[cfg(not(target_os = "linux"))]
        None
    }

    pub fn spawn(&self, command: Command, role: Role) -> Result<ManagedProcess> {
        #[cfg(target_os = "linux")]
        let command = {
            let mut command = command;
            self.placement.place(&mut command, role)?;
            command
        };
        #[cfg(not(target_os = "linux"))]
        let _ = role;
        ManagedProcess::spawn(command)
    }
}

/// Local probes only. The launcher enforces the limits when the run starts.
pub type ResourceCheck = (&'static str, bool, Result<String>);
pub fn diagnose(
    budget: crate::config::ResourceBudget,
    lang: crate::tui::Lang,
) -> Vec<ResourceCheck> {
    #[cfg(target_os = "linux")]
    {
        super::linux::diagnose(budget, lang)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let memory = budget.memory_limit_mib.is_some();
        vec![(
            "resources.memory",
            memory,
            if memory {
                Err(anyhow::anyhow!(
                    "{}",
                    lang.pick(
                        "a memory limit requires Linux with delegated cgroup v2",
                        "内存限制需要在 Linux 上委派 cgroup v2 控制器"
                    )
                ))
            } else {
                Ok(
                    lang.pick("macOS passes thread counts to solvers without enforcing CPU or memory limits","macOS 向求解器传递线程数，不强制限制 CPU 或内存")
                        .into(),
                )
            },
        )]
    }
}
