use anyhow::{Context, Result};
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    path::Path,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
};

pub const GRACE: Duration = Duration::from_millis(900);

/// One independent process group. The owner is responsible for waiting on it.
pub struct ManagedProcess {
    pub child: Child,
    group: Pid,
    cleaned: bool,
    registration: Option<super::resources::Registration>,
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
            registration: None,
        })
    }

    pub fn track(&mut self, registration: super::resources::Registration) {
        self.registration = Some(registration);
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

pub async fn capture(
    mut command: Command,
    deadline: Duration,
) -> Result<(ExitStatus, String, String)> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut process = ManagedProcess::spawn(command)?;
    let mut out = process
        .child
        .stdout
        .take()
        .context("subprocess stdout")?
        .take(16 * 1024);
    let mut err = process
        .child
        .stderr
        .take()
        .context("subprocess stderr")?
        .take(16 * 1024);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let (status, _, _) = tokio::time::timeout(deadline, async {
        tokio::try_join!(
            process.wait(),
            async { Ok(out.read_to_end(&mut stdout).await?) },
            async { Ok(err.read_to_end(&mut stderr).await?) },
        )
    })
    .await
    .context("subprocess timed out")??;
    Ok((
        status,
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    ))
}
