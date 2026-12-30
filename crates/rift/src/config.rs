use crate::cli::{Format, SolveArgs};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use directories::ProjectDirs;
use rift_core::bounds::Finite;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, env, fmt, fs, path::PathBuf, str::FromStr, time::Duration};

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

    pub fn requires_local_installation(self) -> bool {
        matches!(self, Self::Gurobi | Self::Copt)
    }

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
            Self::Open => {
                matches!(backend, "highs" | "scip" | "cbc" | "glpk")
                    || PYTHON_BACKENDS.iter().any(|&(name, _, _)| name == backend)
            }
            Self::All => true,
            Self::Allowlist(list) => list.iter().any(|allowed| allowed == backend),
        }
    }
}

// Keep bundled engines separate from the pinned native solver interfaces.
pub const PYTHON_BACKENDS: [(&str, &str, &str); 5] = [
    ("scipy-highs", "scipy", "scipy.optimize.linprog/milp"),
    ("cp-sat", "ortools", "ortools.sat.python.cp_model"),
    (
        "ortools-scip",
        "ortools",
        "ortools.linear_solver.pywraplp (SCIP)",
    ),
    ("pysat", "python-sat", "pysat.solvers.Solver"),
    ("z3", "z3-solver", "z3"),
];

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
                        ["highs", "scip", "gurobi", "copt", "cbc", "glpk"].contains(&name)
                            || PYTHON_BACKENDS
                                .iter()
                                .any(|&(backend, _, _)| backend == name),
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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_baseline: bool,
    pub backend: Backend,
    pub time_limit: f64,
    pub relative_gap: f64,
    pub inject_solutions: bool,
    pub keep_input: bool,
    pub no_verify: bool,
}

impl Default for SolverSettings {
    fn default() -> Self {
        Self {
            no_baseline: false,
            backend: Backend::Highs,
            time_limit: 3600.0,
            relative_gap: 1e-4,
            inject_solutions: true,
            keep_input: false,
            no_verify: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdaptiveSettings {
    pub model: String,
    pub effort: String,
    pub backends: BackendPolicy,
    pub network: NetworkPolicy,
}

impl Default for AdaptiveSettings {
    fn default() -> Self {
        Self {
            model: "gpt-6.3-astra".into(),
            effort: "high".into(),
            backends: BackendPolicy::Open,
            network: NetworkPolicy::Off,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ObserverSettings {
    pub enabled: bool,
    pub model: String,
    pub effort: String,
    pub start_delay_seconds: u64,
    pub min_interval_seconds: u64,
    pub max_interval_seconds: u64,
}

impl Default for ObserverSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            model: "gpt-6.2-sol".into(),
            effort: "high".into(),
            start_delay_seconds: 7,
            min_interval_seconds: 15,
            max_interval_seconds: 60,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceSettings {
    /// Symmetric default for both lanes.
    pub threads: Option<u32>,
    pub baseline_threads: Option<u32>,
    pub adaptive_threads: Option<u32>,
    /// Shared by all processes of this solve. Omit to inherit host limits.
    pub memory_limit_mib: Option<std::num::NonZeroU32>,
}

impl ResourceSettings {
    fn resolve_threads(
        &mut self,
        both: Option<u32>,
        baseline: Option<u32>,
        adaptive: Option<u32>,
    ) -> Result<(u32, u32)> {
        let default = self.threads.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, |n| (n.get() as u32 / 2).max(1))
        });
        // --threads overrides both file settings. A per-lane flag overrides only that lane.
        let baseline = both
            .or(baseline)
            .or(self.baseline_threads)
            .unwrap_or(default);
        let adaptive = both
            .or(adaptive)
            .or(self.adaptive_threads)
            .unwrap_or(default);
        for (name, count) in [("baseline", baseline), ("adaptive", adaptive)] {
            ensure!(
                count > 0 && i32::try_from(count).is_ok(),
                "invalid {name} thread count {count}"
            );
        }

        // Write the effective settings in a form that reproduces this solve on another host.
        let symmetric = baseline == adaptive;
        self.threads = symmetric.then_some(baseline);
        self.baseline_threads = (!symmetric).then_some(baseline);
        self.adaptive_threads = (!symmetric).then_some(adaptive);
        Ok((baseline, adaptive))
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
    pub output: Option<PathBuf>,
    pub format: Format,
    pub(crate) local_solvers: BTreeMap<&'static str, crate::backend::LocalSolver>,
}

#[derive(Clone, Copy, Debug)]
pub struct ResourceBudget {
    pub time_limit: Duration,
    pub baseline_threads: u32,
    pub adaptive_threads: u32,
    pub memory_limit_mib: Option<std::num::NonZeroU32>,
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
        let solver = &mut self.solver;
        solver.backend = args.backend.unwrap_or(solver.backend);
        solver.time_limit = args.time_limit.unwrap_or(solver.time_limit);
        solver.relative_gap = args.relative_gap.unwrap_or(solver.relative_gap);
        solver.no_baseline |= args.no_baseline;
        ensure!(
            !solver.no_baseline || args.baseline_threads.is_none(),
            "--baseline-threads conflicts with --no-baseline or solver.no_baseline"
        );
        solver.no_verify |= args.no_verify;
        solver.keep_input |= args.keep_input;
        solver.inject_solutions &= !solver.no_baseline && !args.no_inject_solutions;
        self.adaptive.backends = args.agent_backends.unwrap_or(self.adaptive.backends);
        self.adaptive.network = args.network.unwrap_or(self.adaptive.network);
        self.adaptive.model = args.model.unwrap_or(self.adaptive.model);
        self.adaptive.effort = args.effort.unwrap_or(self.adaptive.effort);
        self.observer.model = args.observer_model.unwrap_or(self.observer.model);
        self.observer.effort = args.observer_effort.unwrap_or(self.observer.effort);
        self.observer.enabled &= !args.no_observer;
        self.resources.memory_limit_mib = args.memory_limit_mib.or(self.resources.memory_limit_mib);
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
        let (baseline_threads, adaptive_threads) = self.resources.resolve_threads(
            args.threads,
            args.baseline_threads,
            args.adaptive_threads,
        )?;
        let baseline_threads = if solver.no_baseline {
            self.resources.threads = Some(adaptive_threads);
            self.resources.baseline_threads = None;
            self.resources.adaptive_threads = None;
            0
        } else {
            baseline_threads
        };
        let budget = ResourceBudget {
            time_limit,
            baseline_threads,
            adaptive_threads,
            memory_limit_mib: self.resources.memory_limit_mib,
        };
        Ok(SolveConfig {
            mps: args.mps.context("provide an MPS model path")?,
            settings: self,
            budget,
            gap_limit,
            output: args.output,
            format,
            local_solvers: BTreeMap::new(),
        })
    }
}

fn directories() -> Result<ProjectDirs> {
    ProjectDirs::from("", "", "rift")
        .context("could not determine RIFT's configuration and data directories")
}

pub fn data_dir() -> Result<PathBuf> {
    Ok(rift_core::dependencies::data_dir()?)
}

pub fn config_path() -> Result<PathBuf> {
    match env::var_os("RIFT_CONFIG_FILE") {
        Some(path) => Ok(PathBuf::from(path)),
        None => Ok(directories()?.config_dir().join("config.toml")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use clap::Parser;

    #[test]
    fn formal_verification_is_the_default() -> Result<()> {
        let args = Cli::try_parse_from(["rift", "test.mps"])?.solve;
        assert!(!Settings::default().resolve(args)?.settings.solver.no_verify);
        let direct = Cli::try_parse_from(["rift", "test.mps", "--no-verify"])?.solve;
        let settings = Settings::default().resolve(direct)?.settings;
        assert!(settings.solver.no_verify);
        assert!(
            toml::from_str::<Settings>(&toml::to_string(&settings)?)?
                .solver
                .no_verify
        );
        Ok(())
    }

    #[test]
    fn lane_thread_flags_override_only_the_requested_budgets() -> Result<()> {
        for (file, flags, expected) in [
            ("", "--baseline-threads 2 --adaptive-threads 6", (2, 6)),
            ("baseline_threads=2\nadaptive_threads=6", "", (2, 6)),
            (
                "baseline_threads=2\nadaptive_threads=6",
                "--threads 4",
                (4, 4),
            ),
            ("threads=4", "--baseline-threads 2", (2, 4)),
            (
                "threads=4\nbaseline_threads=2",
                "--adaptive-threads 6",
                (2, 6),
            ),
            (
                "threads=4\nadaptive_threads=6",
                "--baseline-threads 6",
                (6, 6),
            ),
        ] {
            let settings: Settings = toml::from_str(&format!("[resources]\n{file}"))?;
            let inputs = ["rift", "test.mps"]
                .into_iter()
                .chain(flags.split_whitespace());
            let config = settings.resolve(Cli::try_parse_from(inputs)?.solve)?;
            let (b, a) = expected;
            assert_eq!(
                (
                    config.budget.baseline_threads,
                    config.budget.adaptive_threads
                ),
                expected
            );
            let saved: Settings = toml::from_str(&toml::to_string(&config.settings)?)?;
            assert_eq!(saved.resources.threads, (b == a).then_some(b));
            assert_eq!(saved.resources.baseline_threads, (b != a).then_some(b));
            assert_eq!(saved.resources.adaptive_threads, (b != a).then_some(a));
        }
        Ok(())
    }

    #[test]
    fn reject_conflicting_or_invalid_thread_counts() -> Result<()> {
        for flag in ["--baseline-threads", "--adaptive-threads"] {
            let err =
                Cli::try_parse_from(["rift", "solve", "test.mps", "--threads", "4", flag, "2"])
                    .err()
                    .unwrap();
            assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
            for invalid in ["0", "2147483648"] {
                let args = Cli::try_parse_from(["rift", "test.mps", flag, invalid])?;
                assert!(Settings::default().resolve(args.solve).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn memory_limit_is_opt_in_and_overridable() -> Result<()> {
        let args = || Cli::try_parse_from(["rift", "test.mps"]).unwrap().solve;
        assert_eq!(
            Settings::default().resolve(args())?.budget.memory_limit_mib,
            None
        );
        let file: Settings = toml::from_str("[resources]\nmemory_limit_mib=512")?;
        assert_eq!(
            file.clone()
                .resolve(args())?
                .budget
                .memory_limit_mib
                .unwrap()
                .get(),
            512
        );
        let with_limit =
            |value| Cli::try_parse_from(["rift", "test.mps", "--memory-limit-mib", value]);
        assert_eq!(
            file.resolve(with_limit("8192")?.solve)?
                .budget
                .memory_limit_mib
                .unwrap()
                .get(),
            8192
        );
        assert!(with_limit("0").is_err());
        assert!(toml::from_str::<Settings>("[resources]\nmemory_limit_mib=0").is_err());
        Ok(())
    }

    #[test]
    fn pysat_is_allowed_by_default_and_independent_of_cp_sat() {
        let baseline = Backend::Highs;
        assert!(BackendPolicy::default().allows("pysat", baseline));
        assert!(!BackendPolicy::BaselineOnly.allows("pysat", baseline));
        let policy: BackendPolicy = "pysat".parse().unwrap();
        assert!(policy.allows("pysat", baseline));
        assert!(!policy.allows("cp-sat", baseline));
    }

    #[test]
    fn agent_defaults_and_explicit_overrides() -> Result<()> {
        let partial: Settings =
            toml::from_str("[adaptive]\nnetwork='off'\n[observer]\nenabled=true")?;
        let defaults = partial
            .resolve(Cli::try_parse_from(["rift", "test.mps"])?.solve)?
            .settings;
        assert_eq!(defaults.adaptive.model, "gpt-6.3-astra");
        assert_eq!(defaults.observer.model, "gpt-6.2-sol");
        assert_eq!(defaults.adaptive.effort, "high");
        assert_eq!(defaults.observer.effort, "high");

        let file: Settings = toml::from_str(
            "[adaptive]\nmodel='solver'\neffort='medium'\n[observer]\nmodel='reader'\neffort='low'",
        )?;
        let args = Cli::try_parse_from([
            "rift",
            "test.mps",
            "--model",
            "override",
            "--observer-effort",
            "medium",
        ])?;
        let settings = file.resolve(args.solve)?.settings;
        assert_eq!(settings.adaptive.model, "override");
        assert_eq!(settings.adaptive.effort, "medium");
        assert_eq!(settings.observer.model, "reader");
        assert_eq!(settings.observer.effort, "medium");
        Ok(())
    }
}
