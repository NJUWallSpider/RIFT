use super::process::ManagedProcess;
use anyhow::Result;
use rift_core::SessionId;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Controller,
    Baseline,
    Adaptive,
    Observer,
}

impl Role {
    pub const ALL: [Self; 4] = [
        Self::Controller,
        Self::Baseline,
        Self::Adaptive,
        Self::Observer,
    ];
}

#[derive(Clone)]
pub struct LaneControl {
    pub cancel: CancellationToken,
    limited: Arc<AtomicBool>,
}

impl LaneControl {
    fn new(root: &CancellationToken) -> Self {
        Self {
            cancel: root.child_token(),
            limited: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn limited(&self) -> bool {
        self.limited.load(Ordering::Relaxed)
    }

    pub fn limit(&self) {
        self.limited.store(true, Ordering::Relaxed);
        self.cancel.cancel();
    }
}

/// Lane cancellation plus, on Linux, CPU placement. Baseline and Adaptive
/// each get `threads` cores. macOS has no limits beyond the solver's thread
/// count.
pub struct Resources {
    controls: [LaneControl; 4],
    #[cfg(target_os = "linux")]
    placement: super::linux::Placement,
}

impl Resources {
    pub fn prepare(id: SessionId, threads: u32, cancel: &CancellationToken) -> Arc<Self> {
        #[cfg(not(target_os = "linux"))]
        let _ = (id, threads);
        Arc::new(Self {
            controls: Role::ALL.map(|_| LaneControl::new(cancel)),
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

    pub fn control(&self, role: Role) -> LaneControl {
        self.controls[role as usize].clone()
    }

    pub fn spawn(&self, command: Command, role: Role) -> Result<ManagedProcess> {
        #[cfg(target_os = "linux")]
        let command = {
            let mut command = command;
            self.placement.place(&mut command, role);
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
