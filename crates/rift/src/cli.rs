use crate::config::{Backend, BackendPolicy, NetworkPolicy, Theme};
use clap::{Args, Parser, Subcommand, ValueEnum};
use rift_core::ClaimId;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "Run parallel LP/MILP solve lanes on an MPS model",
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
    Solve {
        #[command(flatten)]
        args: Box<SolveArgs>,
    },
    #[command(hide = true)]
    Proof {
        #[command(subcommand)]
        command: FinishCommand,
    },
    /// Submit an immutable Lean model for comparison with this run's input.
    #[command(hide = true)]
    Model {
        #[command(subcommand)]
        command: ModelCommand,
    },
    /// Install pinned dependencies and verify native Lean model compilation.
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
pub enum ModelCommand {
    #[command(hide = true)]
    Compare {
        original: PathBuf,
        expanded: PathBuf,
    },
    Bind {
        #[arg(long)]
        module: String,
        #[arg(long)]
        decl: String,
    },
}

#[derive(Subcommand)]
pub enum FinishCommand {
    #[command(hide = true)]
    Finish { olean: PathBuf },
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
    /// Relative gap tolerance for optimality, expressed as a fraction.
    #[arg(long)]
    pub relative_gap: Option<f64>,
    /// Accept Adaptive mathematical reports without Lean. Candidate solutions still require MIPLIB checks.
    #[arg(long)]
    pub no_verify: bool,
    /// Disable live injection of verified Adaptive solutions into HiGHS MIP.
    #[arg(long)]
    pub no_inject_solutions: bool,
    /// Use the same number of threads for Baseline and Adaptive.
    #[arg(long, conflicts_with_all = ["baseline_threads", "adaptive_threads"])]
    pub threads: Option<u32>,
    /// Cores and solver threads for Baseline.
    #[arg(long)]
    pub baseline_threads: Option<u32>,
    /// Cores shared by Adaptive, Observer and Adaptive's child solvers.
    #[arg(long)]
    pub adaptive_threads: Option<u32>,
    /// Shared solve memory cap in MiB (Linux, requires delegated cgroup v2).
    #[arg(long)]
    pub memory_limit_mib: Option<std::num::NonZeroU32>,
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
    Solution {
        path: PathBuf,
    },
    Bound {
        #[arg(long, allow_hyphen_values = true)]
        value: f64,
    },
    Infeasible,
    Unbounded,
    Retract {
        #[arg(value_parser = |s: &str| s.parse::<u64>().map(ClaimId))]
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
        for name in ["report", "status", "proof", "model", "sandbox-probe"] {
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
            Cli::try_parse_from([
                "rift",
                "model",
                "bind",
                "--module",
                "Base",
                "--decl",
                "baseModel"
            ])?
            .command,
            Some(Command::Model {
                command: ModelCommand::Bind { .. }
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["rift", "proof", "finish", "./olean"])?.command,
            Some(Command::Proof {
                command: FinishCommand::Finish { .. }
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["rift", "report", "solution", "candidate.sol"])?.command,
            Some(Command::Report {
                claim: Report::Solution { .. }
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["rift", "report", "retract", "8"])?.command,
            Some(Command::Report {
                claim: Report::Retract {
                    claim_id: ClaimId(8)
                }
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
