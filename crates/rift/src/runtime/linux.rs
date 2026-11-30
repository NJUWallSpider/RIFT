use super::resources::Role;
use crate::config::ResourceBudget;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
use tokio::process::Command;

#[derive(Debug)]
pub struct Cgroup {
    root: PathBuf,
    previous: File,
    attached: bool,
}

const CGROUP_FS: &str = "/sys/fs/cgroup";
const CONTROLLERS: [&str; 3] = ["cpu", "memory", "pids"];

impl Cgroup {
    pub fn delegated_parent() -> Result<PathBuf> {
        let parent = std::env::var_os("RIFT_CGROUP_ROOT")
            .map(PathBuf::from)
            .map_or_else(current, |root| Ok(root))?;
        let parent = parent.canonicalize()?;
        ensure!(
            parent.starts_with(CGROUP_FS),
            "delegated cgroup must be inside {CGROUP_FS}"
        );
        let enabled = fs::read_to_string(parent.join("cgroup.subtree_control"))?;
        ensure!(
            CONTROLLERS
                .iter()
                .all(|controller| enabled.split_whitespace().any(|name| name == *controller)),
            "the delegated subtree must enable cpu, memory and pids controllers"
        );
        Ok(parent)
    }

    pub fn create(parent: &Path, id: rift_core::SessionId, budget: ResourceBudget) -> Result<Self> {
        let previous = writable(current()?.join("cgroup.procs"))?;
        let root = parent.join(format!("rift-{id}"));
        fs::create_dir(&root)
            .with_context(|| format!("create delegated cgroup {}", root.display()))?;
        let mut group = Self {
            root,
            previous,
            attached: false,
        };
        fs::write(
            group.root.join("cpu.max"),
            format!("{} 100000", u64::from(budget.threads) * 100_000),
        )?;
        fs::write(
            group.root.join("memory.max"),
            budget.memory_bytes.to_string(),
        )?;
        fs::write(group.root.join("memory.swap.max"), "0")?;
        fs::write(group.root.join("pids.max"), "512")?;
        fs::write(
            group.root.join("cgroup.subtree_control"),
            "+cpu +memory +pids",
        )?;
        for role in Role::ALL {
            fs::create_dir(group.role(role))?;
            if role != Role::Controller {
                let _ = writable(group.role(role).join("cgroup.kill"))?;
            }
        }
        fs::write(group.role(Role::Controller).join("cgroup.procs"), "0")?;
        group.attached = true;
        Ok(group)
    }

    pub fn place_child(&self, command: &mut Command, role: Role) -> Result<()> {
        let procs = writable(self.role(role).join("cgroup.procs"))?;
        // The FD is opened in the parent. The pre-exec closure uses a single
        // async-signal-safe write to attach the child before any user code runs.
        unsafe {
            command.pre_exec(move || match rustix::io::write(&procs, b"0") {
                Ok(1) => Ok(()),
                Ok(_) => Err(std::io::ErrorKind::WriteZero.into()),
                Err(error) => Err(error.into()),
            });
        }
        Ok(())
    }

    fn role(&self, role: Role) -> PathBuf {
        self.root.join(role.name())
    }

    pub fn resident_bytes(&self, role: Role) -> Option<u64> {
        read_number(self.role(role).join("memory.current"))
    }

    pub fn total_memory(&self) -> Option<u64> {
        read_number(self.root.join("memory.current"))
    }

    pub fn oom_kills(&self, role: Role) -> u64 {
        fs::read_to_string(self.role(role).join("memory.events.local"))
            .ok()
            .and_then(|data| {
                data.lines()
                    .find_map(|line| line.strip_prefix("oom_kill ")?.parse().ok())
            })
            .unwrap_or(0)
    }

    pub fn kill_lane(&self, role: Role) {
        let _ = fs::write(self.role(role).join("cgroup.kill"), "1");
    }
}

impl Drop for Cgroup {
    fn drop(&mut self) {
        if self.attached
            && let Err(error) = self.previous.write_all(b"0")
        {
            eprintln!("restore original cgroup: {error}");
        }
        for role in Role::ALL {
            let path = self.role(role);
            if role != Role::Controller {
                self.kill_lane(role);
            }
            if let Err(error) = fs::remove_dir(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("remove cgroup {}: {error}", path.display());
            }
        }
        if let Err(error) = fs::remove_dir(&self.root) {
            eprintln!("remove cgroup {}: {error}", self.root.display());
        }
    }
}

fn current() -> Result<PathBuf> {
    let cgroups = fs::read_to_string("/proc/self/cgroup")?;
    let path = cgroups
        .lines()
        .find_map(|line| line.strip_prefix("0::/"))
        .context("cgroup v2 is unavailable")?;
    Ok(Path::new(CGROUP_FS).join(path))
}

fn writable(path: PathBuf) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))
}

fn read_number(path: PathBuf) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}
