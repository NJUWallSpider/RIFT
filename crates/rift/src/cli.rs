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
    #[command(hide = true)]
    Broker {
        #[command(subcommand)]
        command: crate::broker::Action,
    },
    /// Print verified VERIFT paths and the solver environment as JSON.
    SolverEnv {
        /// Print only the shared installation directory.
        #[arg(long)]
        home: bool,
    },
    /// Recheck a finished solve against an independently supplied original model.
    Replay {
        run: PathBuf,
        #[arg(long)]
        model: PathBuf,
    },
    #[command(hide = true)]
    CheckCase {
        model: PathBuf,
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        proof: PathBuf,
        #[arg(
            long,
            allow_hyphen_values = true,
            required_unless_present = "infeasible"
        )]
        bound: Option<String>,
        #[arg(long, conflicts_with = "bound")]
        infeasible: bool,
        #[arg(long)]
        output: PathBuf,
    },
    #[command(hide = true)]
    Finish,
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

/// Help for Adaptive contains only its own capabilities. The socket server
/// remains the authority even if the caller changes its environment.
#[derive(Parser)]
#[command(name = "rift", about = "Report results and inspect the running solve")]
pub enum SessionCli {
    Report {
        #[command(subcommand)]
        claim: Report,
    },
    Status {
        #[arg(long)]
        json: bool,
    },
    Finish,
    Broker {
        #[command(subcommand)]
        command: crate::broker::Action,
    },
    #[command(hide = true)]
    SandboxProbe {
        #[command(subcommand)]
        probe: SandboxProbe,
    },
}
impl SessionCli {
    pub fn parse_session() -> Cli {
        let command = match Self::parse() {
            Self::Report { claim } => Command::Report { claim },
            Self::Status { json } => Command::Status { json },
            Self::Finish => Command::Finish,
            Self::Broker { command } => Command::Broker { command },
            Self::SandboxProbe { probe } => Command::SandboxProbe { probe },
        };
        Cli {
            command: Some(command),
            solve: SolveArgs::default(),
        }
    }
}

#[derive(Clone, Args, Default)]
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
    pub relative_gap: Option<String>,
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
    #[arg(long)]
    pub output: Option<PathBuf>,
    #[arg(long, value_enum)]
    pub format: Option<Format>,
}

#[derive(Subcommand)]
pub enum Report {
    Method {
        path: PathBuf,
    },
    #[command(hide = true)]
    Finish,
    /// Submit a MIPLIB SOL file for independent verification.
    Solution {
        path: PathBuf,
    },
    Bound {
        #[arg(long, allow_hyphen_values = true)]
        value: String,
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
        assert!(command.find_subcommand("benchmark").is_none());
        let help = command.render_long_help().to_string();
        let listed = |name| {
            help.lines()
                .any(|line| line.split_whitespace().next() == Some(name))
        };
        for name in [
            "report",
            "status",
            "sandbox-probe",
            "broker",
            "finish",
            "check-case",
        ] {
            assert!(!listed(name), "{name} appeared in public help");
        }
        for name in [
            "solve", "setup", "login", "logout", "verify", "backends", "doctor", "config", "replay",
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
