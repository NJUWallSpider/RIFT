//! Linux CPU placement. Every lane process is pinned to its own cores with
//! `sched_setaffinity`, and descendants inherit the mask. When the cgroup
//! root is writable, the whole job also runs in a child cgroup whose
//! `cpu.max` covers the cores of both lanes. CPU quotas are best effort.
//! An explicit memory budget requires a working job cgroup.

use super::resources::Role;
use anyhow::{Context, Result, ensure};
use rustix::{
    process::{Pid, Signal},
    thread::CpuSet,
};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

const CGROUP_FS: &str = "/sys/fs/cgroup";
const PERIOD_US: u64 = 100_000;

pub struct Placement {
    /// Baseline cores, then the cores shared by Adaptive and Observer.
    cores: Option<[CpuSet; 2]>,
    cgroup: Option<Cgroup>,
}

impl Placement {
    pub fn new(id: rift_core::SessionId, threads: u32, memory_bytes: Option<u64>) -> Result<Self> {
        let cores = lane_cores(threads).ok();
        let create = || Cgroup::create(&cgroup_root()?, id, u64::from(threads) * 2, memory_bytes);
        let cgroup = if memory_bytes.is_some() {
            Some(create().context(
                "enforcing the solve memory limit requires delegated cgroup v2 CPU and memory controllers",
            )?)
        } else {
            cores.as_ref().and_then(|_| create().ok())
        };
        Ok(Self { cores, cgroup })
    }

    pub fn enforcement(&self) -> &'static str {
        match (&self.cgroup, &self.cores) {
            (Some(_), _) => "cgroup",
            (None, Some(_)) => "affinity",
            (None, None) => "none",
        }
    }

    pub fn place(&self, command: &mut Command, role: Role) {
        let cores = self.cores.map(|[baseline, agents]| match role {
            Role::Baseline => baseline,
            Role::Adaptive | Role::Observer => agents,
        });
        let parent = Pid::from_raw(std::process::id() as i32);
        // Only async-signal-safe system calls run between fork and exec. The
        // death signal fires when the spawning thread exits; RIFT spawns from
        // its long-lived runtime threads.
        unsafe {
            command.pre_exec(move || {
                rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
                if rustix::process::getppid() != parent {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                if let Some(cores) = &cores {
                    rustix::thread::sched_setaffinity(None, cores)?;
                }
                Ok(())
            });
        }
    }
}

/// Split the cores this process may use: Baseline takes the first
/// `threads`, the agents the next `threads`. Short machines wrap around.
fn lane_cores(threads: u32) -> Result<[CpuSet; 2]> {
    let allowed = rustix::thread::sched_getaffinity(None)?;
    let available: Vec<usize> = (0..CpuSet::MAX_CPU)
        .filter(|&cpu| allowed.is_set(cpu))
        .collect();
    ensure!(!available.is_empty(), "no CPUs in the affinity mask");
    let threads = threads as usize;
    let mut lanes = [CpuSet::new(), CpuSet::new()];
    for (lane, set) in lanes.iter_mut().enumerate() {
        for index in lane * threads..(lane + 1) * threads {
            set.set(available[index % available.len()]);
        }
    }
    Ok(lanes)
}

struct Cgroup {
    root: PathBuf,
    previous: File,
}

impl Cgroup {
    /// Create `rift-<id>` under `parent`, cap it at `cpus` cores and move
    /// this process into it so every lane shares the quota.
    fn create(
        parent: &Path,
        id: rift_core::SessionId,
        cpus: u64,
        memory_bytes: Option<u64>,
    ) -> Result<Self> {
        let controllers = fs::read_to_string(parent.join("cgroup.controllers"))
            .with_context(|| format!("read {}", parent.display()))?;
        let required: &[&str] = if memory_bytes.is_some() {
            &["cpu", "memory"]
        } else {
            &["cpu"]
        };
        for &name in required {
            ensure!(
                controllers.split_whitespace().any(|c| c == name),
                "the {name} controller is not delegated to {}",
                parent.display()
            );
        }
        vacate(parent)?;
        let subtree = parent.join("cgroup.subtree_control");
        let enabled = fs::read_to_string(&subtree)?;
        for &name in required {
            if !enabled.split_whitespace().any(|c| c == name) {
                fs::write(&subtree, format!("+{name}"))
                    .with_context(|| format!("enable {name} in {}", subtree.display()))?;
            }
        }
        // Read after `vacate`, which may have moved this process.
        let previous = writable(&current()?.join("cgroup.procs"))?;
        let root = parent.join(format!("rift-{id}"));
        fs::create_dir(&root).with_context(|| format!("create {}", root.display()))?;
        let mut group = Self { root, previous };
        group.configure(cpus, memory_bytes)?;
        Ok(group)
    }

    fn configure(&mut self, cpus: u64, memory_bytes: Option<u64>) -> Result<()> {
        fs::write(
            self.root.join("cpu.max"),
            format!("{} {PERIOD_US}", cpus * PERIOD_US),
        )
        .context("write cpu.max")?;
        if let Some(bytes) = memory_bytes {
            fs::write(self.root.join("memory.max"), bytes.to_string())
                .context("write memory.max")?;
        }
        fs::write(self.root.join("cgroup.procs"), "0").context("join the job cgroup")?;
        Ok(())
    }
}

impl Drop for Cgroup {
    fn drop(&mut self) {
        // Leave first, then kill stray descendants so the directory empties.
        let _ = self.previous.write_all(b"0");
        let _ = fs::write(self.root.join("cgroup.kill"), "1");
        for _ in 0..50 {
            match fs::remove_dir(&self.root) {
                Err(error)
                    if error.raw_os_error() == Some(rustix::io::Errno::BUSY.raw_os_error()) =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => return,
            }
        }
    }
}

/// cgroup v2 cannot enable controllers for the children of a cgroup that
/// holds processes. Move them into a `launcher` leaf first, as systemd's
/// `DelegateSubgroup=launcher` does.
fn vacate(parent: &Path) -> Result<()> {
    let leaf = parent.join("launcher");
    for _ in 0..3 {
        let procs = fs::read_to_string(parent.join("cgroup.procs"))?;
        if procs.trim().is_empty() {
            return Ok(());
        }
        match fs::create_dir(&leaf) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(error).with_context(|| format!("create {}", leaf.display()));
            }
            _ => {}
        }
        let mut target = writable(&leaf.join("cgroup.procs"))?;
        for pid in procs.split_whitespace() {
            match target.write_all(pid.as_bytes()) {
                Err(error)
                    if error.raw_os_error() != Some(rustix::io::Errno::SRCH.raw_os_error()) =>
                {
                    return Err(error)
                        .with_context(|| format!("move process {pid} into {}", leaf.display()));
                }
                _ => {}
            }
        }
    }
    ensure!(
        fs::read_to_string(parent.join("cgroup.procs"))?
            .trim()
            .is_empty(),
        "processes keep starting in {}",
        parent.display()
    );
    Ok(())
}

/// `RIFT_CGROUP_ROOT` if set, otherwise the cgroup this process runs in.
fn cgroup_root() -> Result<PathBuf> {
    let root = std::env::var_os("RIFT_CGROUP_ROOT")
        .map(PathBuf::from)
        .map_or_else(current, Ok)?
        .canonicalize()?;
    ensure!(
        root.starts_with(CGROUP_FS),
        "the cgroup root must be inside {CGROUP_FS}"
    );
    Ok(root)
}

fn current() -> Result<PathBuf> {
    let cgroups = fs::read_to_string("/proc/self/cgroup")?;
    let path = cgroups
        .lines()
        .find_map(|line| line.strip_prefix("0::/"))
        .context("cgroup v2 is unavailable")?;
    Ok(Path::new(CGROUP_FS).join(path))
}

fn writable(path: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .open(path)
        .with_context(|| format!("open {}", path.display()))
}

fn ranges(set: &CpuSet) -> String {
    let cpus: Vec<usize> = (0..CpuSet::MAX_CPU)
        .filter(|&cpu| set.is_set(cpu))
        .collect();
    let mut parts = Vec::new();
    let mut start = 0;
    while start < cpus.len() {
        let mut end = start;
        while end + 1 < cpus.len() && cpus[end + 1] == cpus[end] + 1 {
            end += 1;
        }
        parts.push(if start == end {
            cpus[start].to_string()
        } else {
            format!("{}-{}", cpus[start], cpus[end])
        });
        start = end + 1;
    }
    parts.join(",")
}

pub fn diagnose() -> Vec<(&'static str, String)> {
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() as u32 / 2).max(1));
    let affinity = match lane_cores(threads) {
        Ok([baseline, agents]) => format!(
            "Baseline {}, Adaptive {} (default --threads {threads})",
            ranges(&baseline),
            ranges(&agents)
        ),
        Err(error) => format!("unavailable ({error:#})"),
    };
    let source = if std::env::var_os("RIFT_CGROUP_ROOT").is_some() {
        "RIFT_CGROUP_ROOT"
    } else {
        "current cgroup"
    };
    let cgroup = match cgroup_root() {
        Err(error) => format!("unavailable ({error:#}); only CPU affinity applies"),
        Ok(root) => {
            let id = rift_core::SessionId(uuid::Uuid::new_v4());
            match Cgroup::create(&root, id, u64::from(threads) * 2, None) {
                Ok(group) => {
                    drop(group);
                    format!("writable, cpu.max enabled ({source} {})", root.display())
                }
                Err(error) => format!(
                    "not writable ({error:#}); only CPU affinity applies ({source} {})",
                    root.display()
                ),
            }
        }
    };
    vec![("CPU affinity", affinity), ("cgroup", cgroup)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;

    async fn output(placement: &Placement, role: Role, script: &str) -> Result<String> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]).stdout(Stdio::piped());
        placement.place(&mut command, role);
        let mut child = command.spawn()?;
        let mut text = String::new();
        child
            .stdout
            .take()
            .context("child stdout")?
            .read_to_string(&mut text)
            .await?;
        ensure!(child.wait().await?.success(), "probe failed");
        Ok(text)
    }

    #[tokio::test]
    async fn lanes_are_pinned_to_separate_cores() -> Result<()> {
        let placement = Placement::new(rift_core::SessionId(uuid::Uuid::new_v4()), 1, None)?;
        let [baseline, agents] = placement.cores.context("affinity")?;
        let mask = "grep Cpus_allowed_list /proc/self/status";
        let read = |text: String| {
            text.split_whitespace()
                .last()
                .unwrap_or_default()
                .to_owned()
        };
        assert_eq!(
            read(output(&placement, Role::Baseline, mask).await?),
            ranges(&baseline)
        );
        assert_eq!(
            read(output(&placement, Role::Adaptive, mask).await?),
            ranges(&agents)
        );
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a delegated cgroup v2 subtree with cpu and memory"]
    async fn solve_memory_budget_is_shared_by_both_lanes() -> Result<()> {
        let id = rift_core::SessionId(uuid::Uuid::new_v4());
        let root = cgroup_root()?.join(format!("rift-{id}"));
        let bytes = 8192_u64 << 20;
        let placement = Placement::new(id, 1, Some(bytes))?;
        assert_eq!(
            fs::read_to_string(root.join("memory.max"))?.trim(),
            bytes.to_string()
        );
        for role in [Role::Baseline, Role::Adaptive, Role::Observer] {
            let child = output(&placement, role, "cat /proc/self/cgroup").await?;
            assert!(child.trim().ends_with(&format!("/rift-{id}")), "{child}");
        }
        drop(placement);
        assert!(!root.exists());
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires RIFT_CGROUP_ROOT to name a writable delegated cgroup v2 subtree"]
    async fn job_cgroup_caps_cpu_and_is_removed() -> Result<()> {
        let id = rift_core::SessionId(uuid::Uuid::new_v4());
        let root = cgroup_root()?.join(format!("rift-{id}"));
        let placement = Placement::new(id, 2, None)?;
        assert_eq!(placement.enforcement(), "cgroup");
        if root.join("memory.max").exists() {
            assert_eq!(fs::read_to_string(root.join("memory.max"))?.trim(), "max");
        }
        assert_eq!(
            fs::read_to_string(root.join("cpu.max"))?.trim(),
            "400000 100000"
        );
        assert!(
            current()?.ends_with(format!("rift-{id}")),
            "the supervisor joins the job cgroup"
        );
        let child = output(&placement, Role::Baseline, "cat /proc/self/cgroup").await?;
        assert!(child.trim().ends_with(&format!("/rift-{id}")), "{child}");
        drop(placement);
        assert!(!root.exists(), "job cgroup survived");
        Ok(())
    }
}
