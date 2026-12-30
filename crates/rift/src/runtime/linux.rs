//! Linux placement for both solving lanes. Symmetric runs retain the
//! affinity fallback. An asymmetric run requires a delegated cgroup with
//! a shared quota and separate quotas and physical cores for both lanes.

use super::resources::{CgroupLimits, LaneCgroups, Role};
use anyhow::{Context, Result, ensure};
use rustix::{
    process::{Pid, Signal},
    thread::CpuSet,
};
use std::{
    collections::BTreeMap,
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
    pub fn new(
        id: rift_core::SessionId,
        baseline: u32,
        adaptive: u32,
        memory_bytes: Option<u64>,
    ) -> Result<Self> {
        let total = u64::from(baseline) + u64::from(adaptive);
        if baseline != 0 && baseline != adaptive {
            let cores = physical_lane_cores(baseline, adaptive)?;
            let parent = cgroup_root()?;
            ensure!(
                current()?.starts_with(&parent),
                "the delegated cgroup must contain the solve launcher",
            );
            let cgroup = Cgroup::create(&parent, id, total, memory_bytes, Some(&cores)).context(
                "asymmetric placement needs delegated cgroup v2 CPU and cpuset controllers. Try systemd-run --user --scope -p Delegate=yes rift solve ...",
            )?;
            return Ok(Self {
                cores: Some(cores),
                cgroup: Some(cgroup),
            });
        }

        let cores = lane_cores(baseline, adaptive).ok();
        let create = || Cgroup::create(&cgroup_root()?, id, total, memory_bytes, None);
        let cgroup = if memory_bytes.is_some() {
            Some(create().context(
                "enforcing the solve memory limit requires delegated cgroup v2 CPU and memory controllers",
            )?)
        } else {
            cores.as_ref().and_then(|_| create().ok())
        };
        Ok(Self { cores, cgroup })
    }

    pub fn lane_limits(&self) -> Option<&LaneCgroups> {
        self.cgroup.as_ref()?.limits.as_ref()
    }

    pub fn enforcement(&self) -> &'static str {
        match (&self.cgroup, &self.cores) {
            (Some(_), _) => "cgroup",
            (None, Some(_)) => "affinity",
            (None, None) => "none",
        }
    }

    pub fn place(&self, command: &mut Command, role: Role) -> Result<()> {
        let index = match role {
            Role::Baseline => 0,
            Role::Adaptive | Role::Observer => 1,
        };
        let cores = self.cores.map(|cores| cores[index]);
        let lane = self
            .lane_limits()
            .map(|limits| [&limits.baseline, &limits.adaptive][index])
            .map(|lane| writable(&lane.path.join("cgroup.procs")))
            .transpose()?;
        let parent = Pid::from_raw(std::process::id() as i32);
        // Only async-signal-safe system calls run between fork and exec.
        // The supervisor runs in Adaptive's cpuset. Baseline must move to
        // its own cgroup before it can request its own CPU mask.
        unsafe {
            command.pre_exec(move || {
                rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
                if rustix::process::getppid() != parent {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                if let Some(lane) = &lane
                    && rustix::io::write(lane, b"0")? != 1
                {
                    return Err(std::io::ErrorKind::WriteZero.into());
                }
                if let Some(cores) = &cores {
                    rustix::thread::sched_setaffinity(None, cores)?;
                }
                Ok(())
            });
        }
        Ok(())
    }
}

/// Split the cores this process may use: Baseline takes the first
/// `threads`, the agents the next `threads`. Short machines wrap around.
fn lane_cores(baseline: u32, adaptive: u32) -> Result<[CpuSet; 2]> {
    let allowed = rustix::thread::sched_getaffinity(None)?;
    let available: Vec<usize> = (0..CpuSet::MAX_CPU)
        .filter(|&cpu| allowed.is_set(cpu))
        .collect();
    ensure!(!available.is_empty(), "no CPUs in the affinity mask");
    let mut lanes = [CpuSet::new(), CpuSet::new()];
    let mut start = 0;
    for (set, count) in lanes.iter_mut().zip([baseline, adaptive]) {
        for offset in 0..(count as usize).min(available.len()) {
            set.set(available[(start + offset) % available.len()]);
        }
        start += count as usize;
    }
    Ok(lanes)
}

fn physical_lane_cores(baseline: u32, adaptive: u32) -> Result<[CpuSet; 2]> {
    let allowed = rustix::thread::sched_getaffinity(None)?;
    let available = (0..CpuSet::MAX_CPU).filter(|&cpu| allowed.is_set(cpu));
    select_cores(
        baseline,
        adaptive,
        available.map(|cpu| {
            let root = Path::new("/sys/devices/system/cpu").join(format!("cpu{cpu}"));
            let core = first_cpu(&root.join("topology/thread_siblings_list"))?;
            let cache = fs::read_dir(root.join("cache"))?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .find(|entry| {
                    fs::read_to_string(entry.join("level")).is_ok_and(|level| level.trim() == "3")
                })
                .with_context(|| format!("find the L3 cache for CPU {cpu}"))?;
            let group = first_cpu(&cache.join("shared_cpu_list"))?;
            Ok((cpu, core, group))
        }),
    )
}

// Only count one logical CPU per physical core, even when both SMT siblings
// are allowed. The first complete L3 group wins.
fn select_cores(
    baseline: u32,
    adaptive: u32,
    topology: impl Iterator<Item = Result<(usize, usize, usize)>>,
) -> Result<[CpuSet; 2]> {
    let needed = baseline as usize + adaptive as usize;
    let mut caches = BTreeMap::<usize, BTreeMap<usize, usize>>::new();
    for entry in topology {
        let (cpu, core, group) = entry?;
        let available = caches.entry(group).or_default();
        available.entry(core).or_insert(cpu);
        if available.len() >= needed {
            let mut lanes = [CpuSet::new(), CpuSet::new()];
            for (index, cpu) in available.values().copied().enumerate() {
                lanes[usize::from(index >= baseline as usize)].set(cpu);
            }
            return Ok(lanes);
        }
    }
    anyhow::bail!(
        "asymmetric placement needs {needed} distinct physical cores sharing one L3 cache"
    )
}

fn first_cpu(path: &Path) -> Result<usize> {
    fs::read_to_string(path)
        .with_context(|| format!("read {}", path.display()))?
        .trim()
        .split([',', '-'])
        .next()
        .context("empty CPU list")?
        .parse()
        .with_context(|| format!("parse {}", path.display()))
}

struct Cgroup {
    root: PathBuf,
    previous: File,
    limits: Option<LaneCgroups>,
}

impl Cgroup {
    fn create(
        parent: &Path,
        id: rift_core::SessionId,
        cpus: u64,
        memory_bytes: Option<u64>,
        cores: Option<&[CpuSet; 2]>,
    ) -> Result<Self> {
        let controllers = fs::read_to_string(parent.join("cgroup.controllers"))
            .with_context(|| format!("read {}", parent.display()))?;
        let available = |name| controllers.split_whitespace().any(|c| c == name);
        let mut required = vec!["cpu"];
        if memory_bytes.is_some() || (cores.is_some() && available("memory")) {
            required.push("memory");
        }
        if cores.is_some() {
            required.push("cpuset");
            let procs = fs::read_to_string(parent.join("cgroup.procs"))?;
            let own_pid = std::process::id().to_string();
            ensure!(
                procs.split_whitespace().all(|pid| pid == own_pid),
                "the asymmetric cgroup root contains another process",
            );
        }
        enable(parent, &required, &controllers)?;
        // Read after moving the launcher, which may have been in the root.
        let previous = writable(&current()?.join("cgroup.procs"))?;
        let root = parent.join(format!("rift-{id}"));
        fs::create_dir(&root).with_context(|| format!("create {}", root.display()))?;
        let mut group = Self {
            root,
            previous,
            limits: None,
        };
        write_quota(&group.root, cpus)?;
        if let Some(bytes) = memory_bytes {
            fs::write(group.root.join("memory.max"), bytes.to_string())
                .context("write memory.max")?;
        }
        if let Some(cores) = cores {
            group.split(cores, memory_bytes, &required)?;
        } else {
            fs::write(group.root.join("cgroup.procs"), "0").context("join the job cgroup")?;
        }
        Ok(group)
    }

    fn split(
        &mut self,
        cores: &[CpuSet; 2],
        memory_bytes: Option<u64>,
        required: &[&str],
    ) -> Result<()> {
        let mut union = CpuSet::new();
        for cpu in (0..CpuSet::MAX_CPU).filter(|&cpu| cores.iter().any(|set| set.is_set(cpu))) {
            union.set(cpu);
        }
        fs::write(self.root.join("cpuset.cpus"), ranges(&union)).context("pin the solve cgroup")?;
        let controllers = fs::read_to_string(self.root.join("cgroup.controllers"))?;
        enable(&self.root, required, &controllers)?;

        let lanes = [self.root.join("baseline"), self.root.join("adaptive")];
        for (lane, set) in lanes.iter().zip(cores) {
            fs::create_dir(lane).with_context(|| format!("create {}", lane.display()))?;
            fs::write(lane.join("cpuset.cpus"), ranges(set))
                .with_context(|| format!("pin {}", lane.display()))?;
            write_quota(lane, u64::from(set.count()))?;
        }
        self.limits = Some(LaneCgroups {
            session: read_limits(&self.root, &union, memory_bytes)?,
            baseline: read_limits(&lanes[0], &cores[0], None)?,
            adaptive: read_limits(&lanes[1], &cores[1], None)?,
        });
        // Model preparation, solution checks and proof handling share
        // Adaptive's cores, leaving the Baseline cores to its worker.
        fs::write(lanes[1].join("cgroup.procs"), "0").context("join the Adaptive cgroup")?;
        Ok(())
    }
}

impl Drop for Cgroup {
    fn drop(&mut self) {
        // Never kill a group while the supervisor is still in it.
        if self.previous.write_all(b"0").is_err() {
            return;
        }
        let _ = fs::write(self.root.join("cgroup.kill"), "1");
        // Also remove partially configured lanes if setup failed.
        let lanes = [self.root.join("baseline"), self.root.join("adaptive")];
        for _ in 0..50 {
            for lane in &lanes {
                let _ = fs::remove_dir(lane);
            }
            match fs::remove_dir(&self.root) {
                Err(error)
                    if error.kind() == std::io::ErrorKind::DirectoryNotEmpty
                        || error.raw_os_error() == Some(rustix::io::Errno::BUSY.raw_os_error()) =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => return,
            }
        }
    }
}

fn enable(parent: &Path, required: &[&str], controllers: &str) -> Result<()> {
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
    Ok(())
}

fn write_quota(path: &Path, cpus: u64) -> Result<()> {
    fs::write(
        path.join("cpu.max"),
        format!("{} {PERIOD_US}", cpus * PERIOD_US),
    )
    .with_context(|| format!("write cpu.max in {}", path.display()))
}

fn read_limits(path: &Path, cores: &CpuSet, memory_bytes: Option<u64>) -> Result<CgroupLimits> {
    let cpus = fs::read_to_string(path.join("cpuset.cpus.effective"))?
        .trim()
        .to_owned();
    let cpu_max = fs::read_to_string(path.join("cpu.max"))?.trim().to_owned();
    let memory_max = match fs::read_to_string(path.join("memory.max")) {
        Ok(text) => Some(text.trim().to_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    ensure!(
        cpus == ranges(cores)
            && cpu_max == format!("{} {PERIOD_US}", u64::from(cores.count()) * PERIOD_US)
            && memory_bytes.map_or_else(
                || memory_max.as_deref().is_none_or(|current| current == "max"),
                |bytes| memory_max
                    .as_deref()
                    .is_some_and(|current| current == bytes.to_string()),
            ),
        "unexpected effective cgroup limits in {}",
        path.display()
    );
    Ok(CgroupLimits {
        path: path.to_owned(),
        cpuset_cpus_effective: cpus,
        cpu_max,
        memory_max,
    })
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

fn check_delegation(asymmetric: bool, memory: bool, lang: crate::tui::Lang) -> Result<String> {
    use rustix::fs::{Access, access};
    let root = cgroup_root()?;
    let launcher = current()?;
    if asymmetric {
        ensure!(
            launcher.starts_with(&root),
            "the delegated cgroup must contain the solve launcher"
        );
        let pids = fs::read_to_string(root.join("cgroup.procs"))?;
        let own = std::process::id().to_string();
        ensure!(
            pids.split_whitespace().all(|pid| pid == own),
            "the asymmetric cgroup root contains another process"
        );
    }
    let available = fs::read_to_string(root.join("cgroup.controllers"))?;
    for (controller, needed) in [("cpu", true), ("cpuset", asymmetric), ("memory", memory)] {
        ensure!(
            !needed || available.split_whitespace().any(|c| c == controller),
            "the {controller} controller is not delegated to {}",
            root.display()
        );
    }
    for path in [
        &root,
        &root.join("cgroup.subtree_control"),
        &launcher.join("cgroup.procs"),
    ] {
        access(path, Access::WRITE_OK)
            .with_context(|| format!("no write access to {}", path.display()))?;
    }
    Ok(format!(
        "{} · {} ({})",
        root.display(),
        available.trim(),
        lang.pick(
            "read-only check, enforced at launch",
            "只读检查，启动时执行限制"
        )
    ))
}

pub fn diagnose(
    budget: crate::config::ResourceBudget,
    lang: crate::tui::Lang,
) -> Vec<super::resources::ResourceCheck> {
    let baseline = budget.baseline_threads;
    let adaptive = budget.adaptive_threads;
    let asymmetric = baseline != 0 && baseline != adaptive;
    let memory = budget.memory_limit_mib.is_some();
    let affinity = if asymmetric {
        physical_lane_cores(baseline, adaptive)
    } else {
        lane_cores(baseline, adaptive)
    };
    vec![
        (
            "resources.affinity",
            asymmetric,
            affinity.map(|[b, a]| {
                if baseline == 0 {
                    format!("Adaptive {}", ranges(&a))
                } else {
                    format!("Baseline {}, Adaptive {}", ranges(&b), ranges(&a))
                }
            }),
        ),
        (
            "resources.cgroup",
            asymmetric || memory,
            check_delegation(asymmetric, memory, lang),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;

    async fn output(placement: &Placement, role: Role, script: &str) -> Result<String> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]).stdout(Stdio::piped());
        placement.place(&mut command, role)?;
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

    #[test]
    fn split_skips_smt_siblings_and_incomplete_cache_groups() -> Result<()> {
        let small = (0..8).map(|cpu| Ok((cpu, cpu / 2, 0)));
        assert!(select_cores(2, 6, small.clone()).is_err());
        let full = (8..24).map(|cpu| Ok((cpu, cpu / 2, 1)));
        let [baseline, adaptive] = select_cores(2, 6, small.chain(full))?;
        assert_eq!(ranges(&baseline), "8,10");
        assert_eq!(ranges(&adaptive), "12,14,16,18,20,22");
        Ok(())
    }

    #[test]
    fn adaptive_only_reserves_no_baseline_cores() -> Result<()> {
        let [disabled, agents] = lane_cores(0, 1)?;
        let [first, _] = lane_cores(1, 1)?;
        assert!(ranges(&disabled).is_empty());
        assert_eq!(ranges(&agents), ranges(&first));
        Ok(())
    }

    #[tokio::test]
    async fn lanes_are_pinned_to_separate_cores() -> Result<()> {
        let placement = Placement::new(rift_core::SessionId(uuid::Uuid::new_v4()), 1, 1, None)?;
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
    #[ignore = "requires eight cores sharing L3 and delegated cgroup v2 CPU and cpuset"]
    async fn asymmetric_lanes_enforce_limits_under_load() -> Result<()> {
        const LOAD: &str = r#"exec /usr/bin/python3 - <<'PYLOAD'
import json
import os
import time
from pathlib import Path

def evidence():
    return {"cpus": sorted(os.sched_getaffinity(0)),
            "cgroup": Path("/proc/self/cgroup").read_text().strip().removeprefix("0::")}

print(json.dumps(evidence()), flush=True)
deadline = time.monotonic() + 3
children = []
for idx in range(2 * len(os.sched_getaffinity(0))):
    pid = os.fork()
    if pid == 0:
        if idx == 0:
            print(json.dumps(evidence()), flush=True)
        value = 0
        while time.monotonic() < deadline:
            value = (value * 17 + 19) % 100003
        os._exit(0)
    children.append(pid)
for pid in children:
    assert os.waitpid(pid, 0)[1] == 0
PYLOAD"#;

        fn usage(path: &Path) -> Result<u64> {
            fs::read_to_string(path.join("cpu.stat"))?
                .lines()
                .find_map(|line| line.strip_prefix("usage_usec "))
                .context("missing cpu.stat usage_usec")?
                .parse()
                .context("invalid cpu.stat usage_usec")
        }

        let id = rift_core::SessionId(uuid::Uuid::new_v4());
        let place = Placement::new(id, 2, 6, None)?;
        let limits = place.lane_limits().context("missing lane limits")?;
        assert_eq!(limits.session.cpu_max, "800000 100000");
        assert_eq!(limits.baseline.cpu_max, "200000 100000");
        assert_eq!(limits.adaptive.cpu_max, "600000 100000");
        assert!(
            limits
                .session
                .memory_max
                .as_deref()
                .is_none_or(|max| max == "max")
        );
        for lane in [&limits.baseline, &limits.adaptive] {
            assert!(lane.memory_max.as_deref().is_none_or(|max| max == "max"));
        }
        assert_eq!(current()?, limits.adaptive.path);
        let observer = output(&place, Role::Observer, "cat /proc/self/cgroup").await?;
        assert!(observer.trim().ends_with(&format!("/rift-{id}/adaptive")));
        let baseline = usage(&limits.baseline.path)?;
        let adaptive = usage(&limits.adaptive.path)?;
        let started = std::time::Instant::now();
        let (baseline_probe, adaptive_probe) = tokio::try_join!(
            output(&place, Role::Baseline, LOAD),
            output(&place, Role::Adaptive, LOAD),
        )?;
        let elapsed = started.elapsed().as_secs_f64();
        let [baseline_mask, adaptive_mask] = place.cores.context("missing lane masks")?;
        let mut report = serde_json::Map::new();
        for (name, lane, mask, probes, before) in [
            (
                "baseline",
                &limits.baseline,
                baseline_mask,
                baseline_probe,
                baseline,
            ),
            (
                "adaptive",
                &limits.adaptive,
                adaptive_mask,
                adaptive_probe,
                adaptive,
            ),
        ] {
            let rows: Vec<serde_json::Value> = probes
                .lines()
                .map(serde_json::from_str)
                .collect::<std::result::Result<_, _>>()?;
            assert_eq!(rows.len(), 2);
            let expected: Vec<usize> = (0..CpuSet::MAX_CPU).filter(|&i| mask.is_set(i)).collect();
            let relative = format!("/{}", lane.path.strip_prefix(CGROUP_FS)?.display());
            for row in &rows {
                assert_eq!(row["cpus"], serde_json::json!(expected));
                assert_eq!(row["cgroup"], relative);
            }
            let used = (usage(&lane.path)? - before) as f64 / 1e6;
            let cores = f64::from(mask.count());
            assert!(used > cores, "{name} insufficient CPU load: {used:.2}s");
            assert!(
                used <= cores * (elapsed + 0.15),
                "{name} exceeded its quota: {used:.2}s over {elapsed:.2}s"
            );
            report.insert(
                name.into(),
                serde_json::json!({"cpu_seconds": used, "processes": rows}),
            );
        }
        assert!((0..CpuSet::MAX_CPU).all(|i| !baseline_mask.is_set(i) || !adaptive_mask.is_set(i)));
        println!(
            "{}",
            serde_json::json!({"wall_seconds": elapsed, "limits": limits, "loads": report})
        );
        let root = limits.session.path.clone();
        drop(place);
        assert!(!root.exists(), "job cgroup survived");
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a delegated cgroup v2 subtree with cpu and memory"]
    async fn solve_memory_budget_is_shared_by_both_lanes() -> Result<()> {
        let id = rift_core::SessionId(uuid::Uuid::new_v4());
        let root = cgroup_root()?.join(format!("rift-{id}"));
        let bytes = 8192_u64 << 20;
        let placement = Placement::new(id, 1, 1, Some(bytes))?;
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
        let placement = Placement::new(id, 2, 2, None)?;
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
