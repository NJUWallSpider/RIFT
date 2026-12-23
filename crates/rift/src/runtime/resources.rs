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

/// Doctor lines describing the limits a solve would get on this machine.
pub fn diagnose() -> Vec<(&'static str, String)> {
    #[cfg(target_os = "linux")]
    {
        super::linux::diagnose()
    }
    #[cfg(not(target_os = "linux"))]
    {
        vec![(
            "CPU limits",
            "none on macOS; RIFT only passes --threads to the solvers".into(),
        )]
    }
}
