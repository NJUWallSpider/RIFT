use anyhow::{Context, Result};
use rustix::process::{Pid, Signal, kill_process_group};
use std::{path::Path, process::ExitStatus, time::Duration};
use tokio::process::{Child, Command};

pub const GRACE: Duration = Duration::from_millis(900);

/// One independent process group. The owner is responsible for waiting on it.
pub struct ManagedProcess {
    pub child: Child,
    group: Pid,
    cleaned: bool,
}

impl ManagedProcess {
    pub fn spawn(mut command: Command) -> Result<Self> {
        command.process_group(0).kill_on_drop(true);
        let path = Path::new(command.as_std().get_program()).to_owned();
        let child = command
            .spawn()
            .with_context(|| format!("launch {}", path.display()))?;
        let group = child
            .id()
            .and_then(|id| Pid::from_raw(id as i32))
            .context("child has no process group")?;
        Ok(Self {
            child,
            group,
            cleaned: false,
        })
    }

    pub async fn wait(&mut self) -> Result<ExitStatus> {
        let status = self.child.wait().await?;
        self.cleanup_remaining();
        Ok(status)
    }

    pub async fn terminate(&mut self) -> Result<ExitStatus> {
        let _ = kill_process_group(self.group, Signal::TERM);
        let status = match tokio::time::timeout(GRACE, self.child.wait()).await {
            Ok(waited) => waited?,
            Err(_) => {
                self.cleanup_remaining();
                self.child.wait().await?
            }
        };
        self.cleanup_remaining();
        Ok(status)
    }

    fn cleanup_remaining(&mut self) {
        if !self.cleaned {
            let _ = kill_process_group(self.group, Signal::KILL);
            self.cleaned = true;
        }
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        self.cleanup_remaining();
    }
}
