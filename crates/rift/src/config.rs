use crate::cli::{Format, Profile, SolveArgs};
use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use directories::ProjectDirs;
use rift_core::{bounds::Finite, claim::TrustPolicy};
use serde::{Deserialize, Serialize};
use std::{env, fmt, fs, path::PathBuf, str::FromStr, time::Duration};

const MIB: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    #[default]
    Highs,
    Scip,
    Gurobi,
    Copt,
}

impl Backend {
    pub const ALL: [Self; 4] = [Self::Highs, Self::Scip, Self::Gurobi, Self::Copt];

    pub fn name(self) -> &'static str {
        match self {
            Self::Highs => "highs",
            Self::Scip => "scip",
            Self::Gurobi => "gurobi",
            Self::Copt => "copt",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum BackendPolicy {
    BaselineOnly,
    #[default]
    Open,
    All,
    Allowlist(Vec<String>),
}

impl BackendPolicy {
    /// Report whether this policy permits the named solver backend or library.
    pub fn allows(&self, backend: &str, baseline: Backend) -> bool {
        match self {
            Self::BaselineOnly => baseline.name() == backend,
            Self::Open => matches!(backend, "highs" | "scip" | "cbc" | "glpk" | "ortools"),
            Self::All => true,
            Self::Allowlist(list) => list.iter().any(|allowed| allowed == backend),
        }
    }
}

impl fmt::Display for BackendPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BaselineOnly => f.write_str("baseline-only"),
            Self::Open => f.write_str("open"),
            Self::All => f.write_str("all"),
            Self::Allowlist(list) => f.write_str(&list.join(",")),
        }
    }
}

impl From<BackendPolicy> for String {
    fn from(policy: BackendPolicy) -> Self {
        policy.to_string()
    }
}

impl TryFrom<String> for BackendPolicy {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}

impl FromStr for BackendPolicy {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        Ok(match value {
            "baseline-only" => Self::BaselineOnly,
            "open" => Self::Open,
            "all" => Self::All,
            _ => {
                let mut allowed = Vec::new();
                for name in value.split(',') {
                    ensure!(
                        ["highs", "scip", "gurobi", "copt", "cbc", "glpk", "ortools"]
                            .contains(&name),
                        "unknown allowed backend {name:?}"
                    );
                    if !allowed.iter().any(|item| item == name) {
                        allowed.push(name.to_owned());
                    }
                }
                Self::Allowlist(allowed)
            }
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkPolicy {
    #[default]
    Off,
    On,
}

impl NetworkPolicy {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackagePolicy {
    #[default]
    Offline,
    Online,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResourceMode {
    #[default]
    Auto,
    Hard,
    BestEffort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub solver: SolverSettings,
    pub adaptive: AdaptiveSettings,
    pub observer: ObserverSettings,
    pub resources: ResourceSettings,
    pub ui: UiSettings,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SolverSettings {
    pub backend: Backend,
    pub time_limit: f64,
    pub relative_gap: f64,
    pub trust_agent: bool,
}

impl Default for SolverSettings {
    fn default() -> Self {
        Self {
            backend: Backend::Highs,
            time_limit: 3600.0,
            relative_gap: 1e-4,
            trust_agent: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdaptiveSettings {
    pub model: Option<String>,
    pub effort: String,
    pub backends: BackendPolicy,
    pub network: NetworkPolicy,
    pub packages: PackagePolicy,
}

impl Default for AdaptiveSettings {
    fn default() -> Self {
        Self {
            model: None,
            effort: "high".into(),
            backends: BackendPolicy::Open,
            network: NetworkPolicy::Off,
            packages: PackagePolicy::Offline,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ObserverSettings {
    pub enabled: bool,
    pub model: Option<String>,
    pub effort: String,
    pub start_delay_seconds: u64,
    pub min_interval_seconds: u64,
    pub max_interval_seconds: u64,
}

impl Default for ObserverSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            model: None,
            effort: "low".into(),
            start_delay_seconds: 7,
            min_interval_seconds: 15,
            max_interval_seconds: 60,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceSettings {
    pub threads: Option<u32>,
    pub memory_mib: Option<u64>,
    pub token_limit: Option<u64>,
    pub disk_limit_mib: u64,
    pub enforcement: ResourceMode,
}

impl Default for ResourceSettings {
    fn default() -> Self {
        Self {
            threads: None,
            memory_mib: None,
            token_limit: None,
            disk_limit_mib: 10240,
            enforcement: ResourceMode::Auto,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiSettings {
    pub theme: Theme,
    pub language: String,
    pub refresh_hz: u16,
    pub enabled: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: Theme::Auto,
            language: "auto".into(),
            refresh_hz: 10,
            enabled: true,
        }
    }
}

pub struct SolveConfig {
    pub mps: PathBuf,
    pub settings: Settings,
    pub budget: ResourceBudget,
    pub gap_limit: Finite,
    pub trust_policy: TrustPolicy,
    pub output: Option<PathBuf>,
    pub format: Format,
}

#[derive(Clone, Copy, Debug)]
pub struct ResourceBudget {
    pub time_limit: Duration,
    pub threads: u32,
    pub memory_bytes: u64,
    pub disk_bytes: u64,
    pub token_limit: Option<u64>,
}

impl ResourceBudget {
    pub fn baseline_threads(self) -> u32 {
        self.threads.div_ceil(2)
    }

    pub fn adaptive_threads(self) -> u32 {
        (self.threads / 2).max(1)
    }
}

impl Settings {
    pub fn load() -> Result<Self> {
        let path = config_path()?;
        match fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("invalid {}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
        }
    }

    pub fn resolve(mut self, args: SolveArgs) -> Result<SolveConfig> {
        match args.profile {
            Some(Profile::Research) => {
                self.adaptive.backends = BackendPolicy::BaselineOnly;
                self.adaptive.network = NetworkPolicy::Off;
                self.adaptive.packages = PackagePolicy::Offline;
            }
            Some(Profile::Open) => {
                self.adaptive.backends = BackendPolicy::Open;
                self.adaptive.network = NetworkPolicy::Off;
                self.adaptive.packages = PackagePolicy::Offline;
            }
            Some(Profile::Performance) => self.adaptive.backends = BackendPolicy::All,
            None => {}
        }
        let solver = &mut self.solver;
        solver.backend = args.backend.unwrap_or(solver.backend);
        solver.time_limit = args.time_limit.unwrap_or(solver.time_limit);
        solver.relative_gap = args.relative_gap.unwrap_or(solver.relative_gap);
        if args.trust_agent || args.no_trust_agent {
            solver.trust_agent = args.trust_agent;
        }
        self.adaptive.backends = args.agent_backends.unwrap_or(self.adaptive.backends);
        self.adaptive.network = args.network.unwrap_or(self.adaptive.network);
        self.adaptive.packages = args.packages.unwrap_or(self.adaptive.packages);
        self.adaptive.model = args.model.or(self.adaptive.model);
        self.adaptive.effort = args.effort.unwrap_or(self.adaptive.effort);
        self.observer.model = args.observer_model.or(self.observer.model);
        self.observer.effort = args.observer_effort.unwrap_or(self.observer.effort);
        self.observer.enabled &= !args.no_observer;
        self.resources.threads = args.threads.or(self.resources.threads);
        self.resources.memory_mib = args.memory_mib.or(self.resources.memory_mib);
        self.resources.disk_limit_mib =
            args.disk_limit_mib.unwrap_or(self.resources.disk_limit_mib);
        self.resources.token_limit = args.token_limit.or(self.resources.token_limit);
        self.resources.enforcement = args.resource_mode.unwrap_or(self.resources.enforcement);
        self.ui.theme = args.theme.unwrap_or(self.ui.theme);
        self.ui.language = args.language.unwrap_or(self.ui.language);
        let format = args.format.unwrap_or_default();
        self.ui.enabled &= !args.no_tui && format == Format::Text;

        let time_limit =
            Duration::try_from_secs_f64(solver.time_limit).context("invalid time limit")?;
        ensure!(
            (1..=u128::from(u64::MAX)).contains(&time_limit.as_millis())
                && std::time::Instant::now().checked_add(time_limit).is_some(),
            "time limit must be at least 1 ms and representable on this platform"
        );
        let gap_limit = Finite::try_from(solver.relative_gap).context("invalid relative gap")?;
        ensure!(gap_limit.get() >= 0.0, "relative gap must be nonnegative");
        ensure!(
            (1..=60).contains(&self.ui.refresh_hz),
            "UI refresh_hz must be between 1 and 60"
        );
        ensure!(
            self.observer.min_interval_seconds > 0
                && self.observer.max_interval_seconds >= self.observer.min_interval_seconds,
            "invalid observer reporting interval"
        );
        let threads = self.resources.threads.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, |threads| threads.get() as u32)
        });
        ensure!(
            threads > 0 && i32::try_from(threads).is_ok(),
            "invalid thread count"
        );
        let memory_mib = match self.resources.memory_mib {
            Some(mib) => mib,
            None => available_memory_mib()?,
        };
        self.resources.memory_mib = Some(memory_mib);
        self.resources.threads = Some(threads);
        let budget = ResourceBudget {
            time_limit,
            threads,
            memory_bytes: mib_bytes(memory_mib, "memory budget")?,
            disk_bytes: mib_bytes(self.resources.disk_limit_mib, "disk budget")?,
            token_limit: self.resources.token_limit,
        };
        let trust_policy = if solver.trust_agent {
            TrustPolicy::AgentTrusted
        } else {
            TrustPolicy::Conservative
        };
        Ok(SolveConfig {
            mps: args.mps.context("provide an MPS model path")?,
            settings: self,
            budget,
            gap_limit,
            trust_policy,
            output: args.output,
            format,
        })
    }
}

fn mib_bytes(mib: u64, name: &str) -> Result<u64> {
    match mib.checked_mul(MIB) {
        Some(bytes) if bytes > 0 => Ok(bytes),
        _ => bail!("{name} must be a positive MiB value that fits in u64 bytes"),
    }
}

fn available_memory_mib() -> Result<u64> {
    let mut system = sysinfo::System::new().context("read available memory")?;
    system.refresh_memory();
    Ok((system.available_memory().saturating_mul(3) / 4 / MIB).max(1))
}

fn directories() -> Result<ProjectDirs> {
    ProjectDirs::from("", "", "rift")
        .context("could not determine RIFT's configuration and data directories")
}

pub fn data_dir() -> Result<PathBuf> {
    match env::var_os("RIFT_DATA_DIR") {
        Some(path) => Ok(PathBuf::from(path)),
        None => Ok(directories()?.data_dir().to_owned()),
    }
}

pub fn config_path() -> Result<PathBuf> {
    match env::var_os("RIFT_CONFIG_FILE") {
        Some(path) => Ok(PathBuf::from(path)),
        None => Ok(directories()?.config_dir().join("config.toml")),
    }
}
