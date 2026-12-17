use super::process::ManagedProcess;
use anyhow::Result;
use rift_core::SessionId;
use std::sync::Arc;
use tokio::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Baseline,
    Adaptive,
    Observer,
}

/// CPU placement on Linux. Baseline and Adaptive
/// each get `threads` cores. macOS has no limits beyond the solver's thread
/// count.
pub struct Resources {
    #[cfg(target_os = "linux")]
    placement: super::linux::Placement,
}

impl Resources {
    pub fn prepare(id: SessionId, threads: u32) -> Arc<Self> {
        #[cfg(not(target_os = "linux"))]
        let _ = (id, threads);
        Arc::new(Self {
            #[cfg(target_os = "linux")]
            placement: super::linux::Placement::new(id, threads),
        })
    }

    /// `cgroup`, `affinity` or `none`, recorded in the session manifest.
    pub fn enforcement(&self) -> &'static str {
        #[cfg(target_os = "linux")]
        return self.placement.enforcement();
        #[cfg(not(target_os = "linux"))]
        "none"
    }

    pub fn place(&self, command: &mut Command, role: Role) {
        #[cfg(target_os = "linux")]
        self.placement.place(command, role);
        #[cfg(not(target_os = "linux"))]
        let _ = (command, role);
    }

    pub fn spawn(&self, mut command: Command, role: Role) -> Result<ManagedProcess> {
        self.place(&mut command, role);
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
