use crate::config::{Backend, BackendPolicy, NetworkPolicy, Theme};
use clap::{Args, Parser, Subcommand, ValueEnum};
use rift_core::{ClaimId, proof::ProofMode};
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
    /// Solve an LP or MILP model.
    Solve(Box<SolveArgs>),
    /// Download and verify RIFT's pinned runtime dependencies.
    Setup {
        /// Install optional SCIP or check a locally installed Gurobi or COPT.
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
    /// Check RIFT's Codex login and sign in if needed.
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
    /// Check dependencies, replay a claim, or independently verify a Lean proof.
    Proof {
        /// Directory containing the pinned Lean project.
        #[arg(long, global = true)]
        proof_project: Option<PathBuf>,
        /// Override the standalone proof task deadline in seconds.
        #[arg(long, global = true)]
        task_seconds: Option<u64>,
        #[command(subcommand)]
        command: ProofCommand,
    },
    /// Submit a mathematical claim from the adaptive workspace.
    #[command(hide = true)]
    Report {
        #[command(subcommand)]
        claim: Report,
    },
    /// Read the current controller snapshot from the adaptive workspace.
    #[command(hide = true)]
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Inspect solver worker availability.
    Backends,
    /// Check the local execution environment.
    Doctor,
    /// Inspect the effective RIFT configuration.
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
    /// Policy for proof of Adaptive dual bounds (off, shadow or strict).
    #[arg(long)]
    pub proof_mode: Option<ProofMode>,
    #[arg(long)]
    pub proof_task_seconds: Option<u64>,
    #[arg(long)]
    pub proof_cpus: Option<u32>,
    #[arg(long)]
    pub proof_project: Option<PathBuf>,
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
        evidence: PathBuf,
    },
    Infeasible {
        #[arg(long)]
        evidence: PathBuf,
    },
    Unbounded {
        #[arg(long)]
        evidence: PathBuf,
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

#[derive(Subcommand)]
pub enum ProofCommand {
    /// Check the pinned Lean project and isolation prerequisites.
    Check,
    /// Freeze a model and generate a protected Lean target without starting an agent.
    Prepare {
        model: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        bound: f64,
        #[arg(long)]
        output: PathBuf,
        #[arg(short, long)]
        yes: bool,
    },
    /// Give a saved ProofTask to a new standalone Proof Agent.
    RunTask {
        task: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(short, long)]
        yes: bool,
    },
    /// Start a standalone Proof Agent given an original model and evidence.
    Run {
        model: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        bound: f64,
        #[arg(long)]
        adaptive_workspace: PathBuf,
        #[arg(long)]
        adaptive_transcript: PathBuf,
        #[arg(long)]
        evidence: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(short, long)]
        yes: bool,
    },
    /// Generate a new proof for a finite bound in a historical RIFT session.
    Replay {
        session: PathBuf,
        #[arg(long, value_parser = |s: &str| s.parse::<u64>().map(ClaimId))]
        claim_id: ClaimId,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(short, long)]
        yes: bool,
    },
    /// Regenerate a saved task's target and independently verify a candidate.
    Verify {
        task: PathBuf,
        candidate: PathBuf,
        #[arg(short, long)]
        yes: bool,
    },
    /// Independently certify an exact primal witness for a saved task.
    Witness {
        task: PathBuf,
        certificate: PathBuf,
        /// Certify only feasibility and the exact canonical objective.
        #[arg(long)]
        feasible_only: bool,
        /// Archive the certificate, protected target and result in this new directory.
        #[arg(long)]
        output: PathBuf,
        #[arg(short, long)]
        yes: bool,
    },
    /// Build a shared exact model and prove a bound through its single-column slice.
    Compact {
        task: PathBuf,
        #[arg(long)]
        output: PathBuf,
        /// Verify a saved Lean candidate without starting a Proof Agent.
        #[arg(long, conflicts_with = "prepare_only")]
        candidate: Option<PathBuf>,
        /// Compile the model and Claim without attempting a proof.
        #[arg(long)]
        prepare_only: bool,
        /// Compile an additional bound target on the same model as a warm-cache probe.
        #[arg(long, requires = "prepare_only", allow_hyphen_values = true)]
        warm_bound: Option<f64>,
        #[arg(short, long)]
        yes: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Format {
    #[default]
    Text,
    Json,
    Jsonl,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn public_help_omits_internal_commands() {
        let mut command = Cli::command();
        for name in ["replay", "benchmark"] {
            assert!(command.find_subcommand(name).is_none());
        }
        let help = command.render_long_help().to_string();
        let listed = |name| {
            help.lines()
                .any(|line| line.split_whitespace().next() == Some(name))
        };
        for name in ["report", "status", "sandbox-probe"] {
            assert!(!listed(name), "{name} appeared in public help");
        }
        for name in [
            "solve", "setup", "login", "logout", "verify", "backends", "doctor", "config",
        ] {
            assert!(listed(name), "{name} was missing from public help");
        }
    }

    #[test]
    fn internal_commands_still_parse() -> anyhow::Result<()> {
        assert!(matches!(
            Cli::try_parse_from(["rift", "report", "solution", "candidate.sol"])?.command,
            Some(Command::Report {
                claim: Report::Solution { .. }
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["rift", "status", "--json"])?.command,
            Some(Command::Status { json: true })
        ));
        assert!(matches!(
            Cli::try_parse_from(["rift", "sandbox-probe", "read", "fixture"])?.command,
            Some(Command::SandboxProbe {
                probe: SandboxProbe::Read { .. }
            })
        ));
        Ok(())
    }
}
