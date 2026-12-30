use crate::config::{Backend, BackendPolicy, NetworkPolicy, Theme};
use clap::{Args, Parser, Subcommand, ValueEnum};
use rift_core::ClaimId;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "Solve LP and MIP models with a native solver and a proof-producing agent",
    after_help = "Start with an offline case study\n  rift demo\n  rift start --plan\n\nSet up and solve in one command\n  rift start [model.mps]\n\nOr run each step separately\n  rift setup\n  rift login\n  rift solve model.mps\n\nFind results\n  rift runs list\n  rift runs show <ID>\n  rift verify model.mps --run <ID>\n\nLive solves use remote inference. Model data and tool output can enter the agent context.",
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
    /// Watch the recorded markshare2 solve offline. No setup or login required.
    Demo {
        /// Print a plain-text timeline instead of opening the dashboard.
        #[arg(long)]
        no_tui: bool,
        /// Display language. Defaults to ui.language, then the terminal locale.
        #[arg(long, value_parser = ["en", "zh"])]
        language: Option<String>,
        /// Terminal palette.
        #[arg(long, value_enum, default_value = "auto")]
        theme: Theme,
    },
    /// Prepare RIFT, sign in if needed, then solve a model or the bundled example.
    #[command(
        after_help = "Live solves use remote inference and may consume account quota. For a free offline walkthrough, run rift demo."
    )]
    Start {
        /// Preview the local setup, costs, and data flow. No download, sign-in or solve.
        #[arg(long)]
        plan: bool,
        /// Your .mps or .mps.gz file. Defaults to the built-in first.mps example.
        mps: Option<PathBuf>,
        /// Archive the read-only input snapshot after the run.
        #[arg(long)]
        keep_input: bool,
        /// Approve the required dependency downloads.
        #[arg(short, long)]
        yes: bool,
        /// Run Adaptive without the parallel Baseline worker.
        #[arg(long)]
        no_baseline: bool,
        /// Allow unverified Agent conclusions. Candidate solutions are still checked.
        #[arg(long)]
        no_verify: bool,
        /// Use a device code when signing in on a headless machine.
        #[arg(long)]
        device_auth: bool,
        /// Print the result without opening the dashboard.
        #[arg(long)]
        no_tui: bool,
        /// Wall-clock budget in seconds for the solve.
        #[arg(long)]
        time_limit: Option<f64>,
        /// Prompt, dashboard, summary and Observer language.
        #[arg(long, value_parser = ["en", "zh"])]
        language: Option<String>,
    },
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
    /// Install or update this build of the CLI for the current user.
    Install {
        /// Leave shell startup files unchanged.
        #[arg(long)]
        no_modify_path: bool,
        /// Shell to configure. Defaults to the user's login shell.
        #[arg(long, value_parser = ["bash", "zsh"])]
        shell: Option<String>,
    },
    /// Remove the installed CLI and its PATH entries. Keep sign-in, settings and runs.
    Uninstall,
    /// Install pinned dependencies and verify native Lean model compilation.
    Setup {
        /// Prompt language. Overrides ui.language and the terminal locale.
        #[arg(long, value_parser = ["en", "zh", "auto"])]
        language: Option<String>,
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
        /// Prompt language. Overrides ui.language and the terminal locale.
        #[arg(long, value_parser = ["en", "zh", "auto"])]
        language: Option<String>,
        /// Use OPENAI_API_KEY from the environment.
        #[arg(long, conflicts_with = "device_auth")]
        with_api_key: bool,
        /// Sign in from an SSH or headless session using a device code.
        #[arg(long)]
        device_auth: bool,
        /// Approve downloading the pinned Codex CLI if missing.
        #[arg(short, long)]
        yes: bool,
    },
    /// Sign out of RIFT's Codex profile.
    Logout,
    /// Find saved runs and read their evidence without contacting Codex.
    Runs {
        #[command(subcommand)]
        command: RunsCommand,
    },
    /// Inspect space used by local downloads and runs without deleting files.
    Storage {
        /// Also include build and research files from a source checkout.
        #[arg(long)]
        source: Option<PathBuf>,
        #[command(flatten)]
        display: ReadOptions,
    },
    /// Check a MIPLIB SOL file against an original MPS or MPS.GZ model.
    Verify {
        /// Prompt language. Overrides ui.language and the terminal locale.
        #[arg(long, value_parser = ["en", "zh", "auto"])]
        language: Option<String>,
        model: PathBuf,
        #[arg(required_unless_present = "run", conflicts_with = "run")]
        solution: Option<PathBuf>,
        /// Verify a run's checked solution and match the original model bytes.
        #[arg(long, value_name = "ID")]
        run: Option<String>,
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
    Doctor {
        /// Exit with code 1 when a required local check fails.
        #[arg(long)]
        strict: bool,
        /// Print a human-readable summary or a machine-readable inventory.
        #[arg(long, value_enum, default_value = "text")]
        format: ReadFormat,
        #[arg(long, value_parser = ["en", "zh", "auto"])]
        language: Option<String>,
    },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ReadFormat {
    Text,
    Json,
}

#[derive(Args)]
pub struct ReadOptions {
    #[arg(long, value_enum, default_value = "text")]
    pub format: ReadFormat,
    #[arg(long, value_parser=["en","zh","auto"])]
    pub language: Option<String>,
}

#[derive(Subcommand)]
pub enum RunsCommand {
    /// List recent local runs in descending time order.
    List {
        #[arg(long, default_value = "10")]
        limit: std::num::NonZeroUsize,
        #[command(flatten)]
        display: ReadOptions,
    },
    /// Read a result by UUID, unique prefix (4+ hex digits), or run directory.
    Show {
        id: String,
        #[command(flatten)]
        display: ReadOptions,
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

#[derive(Clone, Default, Args)]
pub struct SolveArgs {
    /// Path to a .mps or .mps.gz model.
    #[arg(required = true)]
    pub mps: Option<PathBuf>,
    /// Archive the read-only input snapshot after the run.
    #[arg(long)]
    pub keep_input: bool,
    /// Approve the downloads required for this solve.
    #[arg(short, long)]
    pub yes: bool,
    /// Run Adaptive without starting the Baseline solver.
    #[arg(long, conflicts_with = "baseline_threads")]
    pub no_baseline: bool,
    /// Native solver for Baseline (default HiGHS).
    #[arg(long, value_enum)]
    pub backend: Option<Backend>,
    /// Wall-clock budget in seconds, including agent work and proof checks.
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
    /// Adaptive solver access. Use open, baseline-only, all or a comma-separated list.
    #[arg(long)]
    pub agent_backends: Option<BackendPolicy>,
    /// Network access for agent tools. Remote inference is still required when off.
    #[arg(long, value_enum)]
    pub network: Option<NetworkPolicy>,
    /// Skip the read-only Observer and its inference calls.
    #[arg(long)]
    pub no_observer: bool,
    /// Print the result without opening the live dashboard.
    #[arg(long)]
    pub no_tui: bool,
    /// Dashboard palette.
    #[arg(long, value_enum)]
    pub theme: Option<Theme>,
    /// Prompt, dashboard, summary and Observer language (en, zh or auto).
    #[arg(long)]
    pub language: Option<String>,
    /// Model for the Adaptive agent.
    #[arg(long)]
    pub model: Option<String>,
    /// Reasoning effort for Adaptive.
    #[arg(long)]
    pub effort: Option<String>,
    /// Model for the read-only Observer.
    #[arg(long)]
    pub observer_model: Option<String>,
    /// Reasoning effort for the Observer.
    #[arg(long)]
    pub observer_effort: Option<String>,
    /// Save another copy of the final result as JSON.
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// Output mode. JSON and JSONL disable the dashboard.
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
            "demo", "start", "solve", "setup", "login", "logout", "verify", "backends", "doctor",
            "config",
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
