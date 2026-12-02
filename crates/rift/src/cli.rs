use crate::config::{Backend, BackendPolicy, NetworkPolicy, Theme};
use clap::{Args, Parser, Subcommand, ValueEnum};
use rift_core::ClaimId;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "Run two independent LP/MILP solve lanes on an MPS model",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true,
    arg_required_else_help = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[command(flatten)]
    pub solve: SolveArgs,
}

#[derive(Subcommand)]
pub enum Command {
    Solve(Box<SolveArgs>),
    /// Download and verify RIFT's pinned runtime dependencies.
    Setup {
        /// Also install the selected optional solvers.
        #[arg(
            long = "with",
            value_delimiter = ',',
            value_enum,
            value_name = "SOLVER"
        )]
        optional: Vec<Backend>,
        /// Approve the required downloads and those selected with --with.
        #[arg(short, long)]
        yes: bool,
    },
    /// Sign in using Codex's official authentication flow.
    Login {
        #[arg(long, conflicts_with = "device_auth")]
        with_api_key: bool,
        #[arg(long)]
        device_auth: bool,
        /// Approve downloading the pinned Codex CLI if missing.
        #[arg(short, long)]
        yes: bool,
    },
    /// Sign out of RIFT's Codex profile.
    Logout,
    /// Check a MIPLIB SOL file against an original MPS or MPS.GZ model.
    Verify {
        model: PathBuf,
        solution: PathBuf,
        /// Approve downloading the pinned checker dependency if missing.
        #[arg(short, long)]
        yes: bool,
    },
    /// Replay the recorded controller events without starting either solve lane.
    Replay {
        session_directory: PathBuf,
        /// Print the reconstructed result as JSON even in an interactive terminal.
        #[arg(long)]
        json: bool,
        /// Set the playback rate (0.25 to 64 times the recorded speed).
        #[arg(long, conflicts_with = "json", value_parser = playback_speed)]
        speed: Option<f64>,
        /// Start playback at this journal event ID.
        #[arg(long, conflicts_with = "json")]
        from_event: Option<u64>,
    },
    /// Summarize recorded benchmark results.
    Benchmark {
        #[command(subcommand)]
        command: BenchmarkCommand,
    },
    /// Submit a mathematical claim from the adaptive workspace.
    Report {
        #[command(subcommand)]
        claim: Report,
    },
    /// Read the current controller snapshot from the adaptive workspace.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Inspect solver worker availability.
    Backends,
    /// Check the local execution environment.
    Doctor,
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    #[command(hide = true)]
    SandboxProbe {
        #[command(subcommand)]
        probe: SandboxProbe,
    },
}

fn playback_speed(input: &str) -> Result<f64, String> {
    input
        .parse::<f64>()
        .ok()
        .filter(|value| (0.25..=64.0).contains(value))
        .ok_or_else(|| "playback speed must be between 0.25 and 64".into())
}

#[derive(Subcommand)]
pub enum BenchmarkCommand {
    /// Count completed sessions by the provenance of their mathematical conclusion.
    Summarize {
        #[arg(required = true, value_name = "SESSION_DIRECTORY")]
        session_directories: Vec<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum SandboxProbe {
    Read {
        path: PathBuf,
    },
    Write {
        path: PathBuf,
        #[arg(long)]
        create: bool,
    },
    Tcp {
        address: std::net::SocketAddr,
    },
    #[cfg(target_os = "macos")]
    Unix {
        path: PathBuf,
    },
    EnvUnset {
        name: String,
    },
}

#[derive(Clone, Args)]
pub struct SolveArgs {
    #[arg(required = true)]
    pub mps: Option<PathBuf>,
    /// Approve the downloads required for this solve.
    #[arg(short, long)]
    pub yes: bool,
    #[arg(long, value_enum)]
    pub backend: Option<Backend>,
    #[arg(long)]
    pub time_limit: Option<f64>,
    #[arg(long)]
    pub relative_gap: Option<f64>,
    #[arg(long)]
    pub threads: Option<u32>,
    #[arg(long)]
    pub token_limit: Option<u64>,
    #[arg(long)]
    pub agent_backends: Option<BackendPolicy>,
    #[arg(long, value_enum)]
    pub network: Option<NetworkPolicy>,
    #[arg(long)]
    pub no_observer: bool,
    #[arg(long)]
    pub no_tui: bool,
    #[arg(long, value_enum)]
    pub theme: Option<Theme>,
    #[arg(long)]
    pub language: Option<String>,
    #[arg(long)]
    pub model: Option<String>,
    #[arg(long)]
    pub effort: Option<String>,
    #[arg(long)]
    pub observer_model: Option<String>,
    #[arg(long)]
    pub observer_effort: Option<String>,
    #[arg(long)]
    pub output: Option<PathBuf>,
    #[arg(long, value_enum)]
    pub format: Option<Format>,
}

#[derive(Subcommand)]
pub enum Report {
    /// Submit a MIPLIB SOL file for independent verification.
    Solution { path: PathBuf },
    Bound {
        #[arg(long, allow_hyphen_values = true)]
        value: f64,
        #[arg(long)]
        evidence: Option<PathBuf>,
    },
    Infeasible {
        #[arg(long)]
        evidence: Option<PathBuf>,
    },
    Optimal {
        #[arg(long)]
        solution_id: u64,
        #[arg(long, allow_hyphen_values = true)]
        bound: f64,
        #[arg(long)]
        evidence: Option<PathBuf>,
    },
    Retract {
        #[arg(long, value_parser = |s: &str| s.parse::<u64>().map(ClaimId))]
        claim_id: ClaimId,
    },
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    Show,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Format {
    #[default]
    Text,
    Json,
    Jsonl,
}
