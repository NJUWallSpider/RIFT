use super::{EventSink, process::ManagedProcess};
use crate::config::{ResourceBudget, ResourceMode};
use anyhow::{Context, Result};
use rift_core::{
    SessionId,
    bounds::Finite,
    event::{Event, ProcessUsage, ResourceUsage},
};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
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

    pub fn name(self) -> &'static str {
        match self {
            Self::Controller => "controller",
            Self::Baseline => "baseline",
            Self::Adaptive => "adaptive",
            Self::Observer => "observer",
        }
    }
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

pub struct Resources {
    budget: ResourceBudget,
    pids: Mutex<[Option<Pid>; 4]>,
    controls: [LaneControl; 4],
    #[cfg(target_os = "linux")]
    cgroup: Option<super::linux::Cgroup>,
}

pub fn diagnose() -> String {
    #[cfg(target_os = "linux")]
    {
        let budget = ResourceBudget {
            time_limit: Duration::from_secs(1),
            threads: 1,
            memory_bytes: 512 << 20,
            disk_bytes: 64 << 20,
            token_limit: None,
        };
        let id = SessionId(uuid::Uuid::new_v4());
        match Resources::prepare(id, budget, ResourceMode::Hard, &CancellationToken::new()) {
            Ok(_) => "hard cgroup v2 available".into(),
            Err(error) => format!("best-effort available, hard cgroup unavailable ({error:#})"),
        }
    }
    #[cfg(target_os = "macos")]
    {
        "best-effort".into()
    }
}

impl Resources {
    pub fn prepare(
        id: SessionId,
        budget: ResourceBudget,
        mode: ResourceMode,
        cancel: &CancellationToken,
    ) -> Result<Arc<Self>> {
        #[cfg(target_os = "linux")]
        let cgroup = if mode == ResourceMode::BestEffort {
            None
        } else {
            let parent = super::linux::Cgroup::delegated_parent().context(
                "Linux hard resource enforcement needs a delegated cgroup v2 subtree; configure RIFT_CGROUP_ROOT or explicitly select --resource-mode best-effort"
            )?;
            Some(
                super::linux::Cgroup::create(&parent, id, budget)
                    .context("prepare Linux hard resource limits")?,
            )
        };
        #[cfg(target_os = "macos")]
        {
            let _ = id;
            anyhow::ensure!(
                mode != ResourceMode::Hard,
                "macOS supports best-effort resource enforcement"
            );
        }
        Ok(Arc::new(Self {
            budget,
            pids: Mutex::new([Some(Pid::from_u32(std::process::id())), None, None, None]),
            controls: Role::ALL.map(|_| LaneControl::new(cancel)),
            #[cfg(target_os = "linux")]
            cgroup,
        }))
    }

    pub fn enforcement(&self) -> &'static str {
        #[cfg(target_os = "linux")]
        if self.cgroup.is_some() {
            return "hard";
        }
        "best_effort"
    }

    pub fn control(&self, role: Role) -> LaneControl {
        self.controls[role as usize].clone()
    }

    pub fn spawn(self: &Arc<Self>, command: Command, role: Role) -> Result<ManagedProcess> {
        #[cfg(target_os = "linux")]
        let command = {
            let mut command = command;
            if let Some(group) = &self.cgroup {
                group.place_child(&mut command, role)?;
            }
            command
        };
        let mut process = ManagedProcess::spawn(command)?;
        let pid = Pid::from_u32(process.child.id().context("launched process has no PID")?);
        self.pids.lock().expect("process registry")[role as usize] = Some(pid);
        process.track(Registration {
            resources: Arc::clone(self),
            role,
            pid,
        });
        Ok(process)
    }

    pub async fn monitor(
        self: Arc<Self>,
        root: PathBuf,
        sink: EventSink,
        cancel: CancellationToken,
    ) {
        let mut system = match System::new() {
            Ok(system) => system,
            Err(error) => {
                let _ = sink
                    .event(Event::RuntimeFailed {
                        detail: format!("resource monitor: {error}"),
                    })
                    .await;
                return;
            }
        };
        let mut timer = tokio::time::interval(Duration::from_secs(1));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut over_memory = 0;
        let mut old_oom = [0; 4];
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = timer.tick() => {}
            }
            let this = Arc::clone(&self);
            let directory = root.clone();
            let sampled = tokio::task::spawn_blocking(move || {
                let (usage, oom) = this.sample(&mut system, &directory);
                (system, usage, oom)
            })
            .await;
            let Ok((next, usage, oom)) = sampled else {
                return;
            };
            system = next;
            if sink.event(Event::ResourceSample { usage }).await.is_err() {
                return;
            }
            if usage.disk_bytes > self.budget.disk_bytes {
                let _ = sink
                    .event(Event::ResourceLimitReached {
                        detail: format!(
                            "session used {} of {} allowed disk bytes",
                            usage.disk_bytes, self.budget.disk_bytes
                        ),
                    })
                    .await;
                return;
            }
            for role in [Role::Baseline, Role::Adaptive, Role::Observer] {
                let index = role as usize;
                if oom[index] > old_oom[index] {
                    self.limit(role);
                }
            }
            old_oom = oom;
            if usage.memory_bytes > self.budget.memory_bytes {
                over_memory += 1;
            } else {
                over_memory = 0;
            }
            if over_memory >= 2 {
                let candidates = [
                    (Role::Baseline, usage.baseline.memory_bytes),
                    (Role::Adaptive, usage.adaptive.memory_bytes),
                    (Role::Observer, usage.observer.memory_bytes),
                ];
                let selected = candidates
                    .into_iter()
                    .filter(|(role, memory)| {
                        *memory != 0 && !self.controls[*role as usize].cancel.is_cancelled()
                    })
                    .max_by_key(|(_, memory)| *memory);
                if let Some((role, _)) = selected {
                    self.limit(role);
                    over_memory = 0;
                } else {
                    let _ = sink
                        .event(Event::ResourceLimitReached {
                            detail: format!(
                                "session used {} of {} allowed memory bytes",
                                usage.memory_bytes, self.budget.memory_bytes
                            ),
                        })
                        .await;
                    return;
                }
            }
        }
    }

    fn limit(&self, role: Role) {
        eprintln!("{} exceeded its session resource budget", role.name());
        self.controls[role as usize].limit();
        #[cfg(target_os = "linux")]
        if let Some(group) = &self.cgroup {
            group.kill_lane(role);
        }
    }

    fn sample(&self, system: &mut System, root: &Path) -> (ResourceUsage, [u64; 4]) {
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        let pids = *self.pids.lock().expect("process registry");
        let mut memory = [0_u64; 4];
        let mut cpu = [0.0; 4];
        for (&pid, process) in system.processes() {
            let mut ancestor = Some(pid);
            while let Some(current) = ancestor {
                if let Some(index) = pids
                    .iter()
                    .position(|registered| *registered == Some(current))
                {
                    memory[index] = memory[index].saturating_add(process.memory());
                    cpu[index] += f64::from(process.cpu_usage());
                    break;
                }
                ancestor = system
                    .process(current)
                    .and_then(|parent| parent.parent())
                    .filter(|parent| *parent != current);
            }
        }
        let oom = [0; 4];
        let total = memory
            .iter()
            .fold(0_u64, |total, &bytes| total.saturating_add(bytes));
        #[cfg(target_os = "linux")]
        let (total, oom) = if let Some(group) = &self.cgroup {
            let mut oom = oom;
            for role in Role::ALL {
                let index = role as usize;
                memory[index] = group.resident_bytes(role).unwrap_or(memory[index]);
                oom[index] = group.oom_kills(role);
            }
            (group.total_memory().unwrap_or(total), oom)
        } else {
            (total, oom)
        };
        let [controller, baseline, adaptive, observer] = Role::ALL.map(|role| ProcessUsage {
            cpu_percent: Finite::try_from(cpu[role as usize]).ok(),
            memory_bytes: memory[role as usize],
        });
        (
            ResourceUsage {
                controller,
                baseline,
                adaptive,
                observer,
                memory_bytes: total,
                disk_bytes: disk_bytes(root),
            },
            oom,
        )
    }
}

pub struct Registration {
    resources: Arc<Resources>,
    role: Role,
    pid: Pid,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut pids = self.resources.pids.lock().expect("process registry");
        if pids[self.role as usize] == Some(self.pid) {
            pids[self.role as usize] = None;
        }
        #[cfg(target_os = "linux")]
        if let Some(group) = &self.resources.cgroup {
            group.kill_lane(self.role);
        }
    }
}

fn disk_bytes(root: &Path) -> u64 {
    let mut stack = vec![root.to_owned()];
    let mut inodes = HashSet::new();
    let mut total = 0_u64;
    while let Some(path) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if let Ok(entries) = fs::read_dir(&path) {
                stack.extend(entries.filter_map(Result::ok).map(|entry| entry.path()));
            }
        } else if meta.is_file() && inodes.insert((meta.dev(), meta.ino())) {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    #[ignore = "requires a writable delegated cgroup v2 test subtree"]
    async fn hard_cgroup_contains_children_before_exec_and_is_removed() -> Result<()> {
        let id = SessionId(uuid::Uuid::new_v4());
        let cancel = CancellationToken::new();
        let parent = crate::runtime::linux::Cgroup::delegated_parent()?;
        let root = parent.join(format!("rift-{id}"));
        let budget = ResourceBudget {
            time_limit: Duration::from_secs(5),
            threads: 2,
            memory_bytes: 512 << 20,
            disk_bytes: 512 << 20,
            token_limit: None,
        };
        let resources = Resources::prepare(id, budget, ResourceMode::Hard, &cancel)?;
        assert_eq!(resources.enforcement(), "hard");
        assert_eq!(
            fs::read_to_string(root.join("cpu.max"))?.trim(),
            "200000 100000"
        );
        assert_eq!(
            fs::read_to_string(root.join("memory.max"))?.trim(),
            "536870912"
        );
        assert_eq!(
            fs::read_to_string(root.join("memory.swap.max"))?.trim(),
            "0"
        );
        assert_eq!(fs::read_to_string(root.join("pids.max"))?.trim(), "512");
        let mut command = Command::new("/bin/cat");
        command.arg("/proc/self/cgroup").stdout(Stdio::piped());
        let mut process = resources.spawn(command, Role::Baseline)?;
        let mut actual = String::new();
        process
            .child
            .stdout
            .take()
            .context("child stdout")?
            .read_to_string(&mut actual)
            .await?;
        assert!(process.wait().await?.success());
        assert!(
            actual.trim().ends_with(&format!("/rift-{id}/baseline")),
            "{actual}"
        );
        drop(process);
        drop(resources);
        assert!(!root.exists(), "session cgroup survived");
        Ok(())
    }
}
