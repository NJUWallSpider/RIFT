# Configuration

Built-in defaults apply first, then your TOML file, then command-line flags. Use `rift config show` to inspect or export the loaded settings. To see the built-in defaults, point RIFT to an empty file.

```sh
RIFT_CONFIG_FILE=/dev/null rift config show
rift config show > rift.toml
RIFT_CONFIG_FILE="$PWD/rift.toml" rift solve examples/first.mps
```

## Paths and defaults

| Platform | Default data directory | Default settings file |
| --- | --- | --- |
| macOS | `~/Library/Application Support/rift` | `~/Library/Application Support/rift/config.toml` |
| Linux | `~/.local/share/rift` | `~/.config/rift/config.toml` |

Linux honors `XDG_DATA_HOME` and `XDG_CONFIG_HOME`. Use `RIFT_DATA_DIR` for the data directory, which holds the sign-in state, dependency cache, and runs. Use `RIFT_CONFIG_FILE` for the TOML file.

```toml
[solver]
backend = "highs"
time_limit = 3600.0
relative_gap = 0.0001
inject_solutions = true
no_verify = false

[adaptive]
model = "gpt-6.3-astra"
effort = "high"
backends = "open"
network = "off"

[observer]
enabled = true
model = "gpt-6.2-sol"
effort = "high"
start_delay_seconds = 7
min_interval_seconds = 15
max_interval_seconds = 60

[ui]
theme = "auto"
language = "auto"
refresh_hz = 10
enabled = true
```

By default, each lane gets half the available parallelism rounded down, with a minimum of one. Set `threads` under `[resources]` to change this shared default. A lane-specific setting overrides it for that lane. To give Baseline two threads and Adaptive six, add this section.

```toml
[resources]
baseline_threads = 2
adaptive_threads = 6
```

Each lane-specific flag overrides only its own setting. Use `--threads` alone to override both. Adaptive uses the model and reasoning effort in `[adaptive]`. Observer uses its own settings in `[observer]`.

## Common flags

| Flag | Effect |
| --- | --- |
| `--backend highs` | Selects the Baseline solver. The native choices are `highs`, `scip`, `gurobi`, and `copt`. |
| `--no-verify` | Allows Adaptive mathematical reports to end the run without Lean. MIPLIB candidate checks remain mandatory. Set `no_verify = true` under `[solver]` to use this mode by default. [Result semantics](result-semantics.md#completion-and-trust) |
| `--no-inject-solutions` | Disables live solution injection for this run. Set `inject_solutions = false` under `[solver]` to disable it by default. |
| `--time-limit 600` | Sets the solve budget in seconds, including model preparation, Adaptive work, and online checking. Installation and login take place before the clock starts. |
| `--relative-gap 0.001` | Sets the optimality tolerance to 0.1%. Baseline stops when its own dual and the best checked primal meet this tolerance. An Adaptive dual alone cannot trigger this stop. |
| `--threads 4` | Gives both lanes four threads and overrides any asymmetric settings in the configuration file. |
| `--baseline-threads 2 --adaptive-threads 6` | Sets the two lane budgets independently. |
| `--memory-limit-mib 24576` | Limits the entire solve to 24 GiB on Linux. Requires delegated cgroup v2 CPU and memory controllers. |
| `--agent-backends highs,cp-sat,pysat,z3` | Selects the solver interfaces available to Adaptive. |
| `--model` and `--effort` | Select the model and reasoning effort for Adaptive. Observer has `--observer-model` and `--observer-effort`. |
| `--no-observer` and `--no-tui` | Disable reporting by Observer or the interactive display, respectively. |
| `--format text\|json\|jsonl` | Selects text output, a final JSON object, or streamed JSON Lines. |
| `--output result.json` | Writes an additional copy of the final JSON result. |

Run `rift solve --help` for the full CLI reference. Both `.mps` and `.mps.gz` inputs are supported. `rift problem.mps` is shorthand for `rift solve problem.mps`.

### HiGHS solution injection

By default, the Controller forwards an Adaptive solution to a running HiGHS MIP search when it passes MIPLIB verification and improves the best known objective. HiGHS can use it for pruning at its next request for a user solution. The timing depends on the solver. If several improvements arrive between requests, only the best pending solution is needed. Other backends and continuous LPs keep their usual behavior.

Use `rift solve --no-inject-solutions model.mps.gz` to keep the searches separate. Verification and the combined result still include solutions from both lanes. The run's `config.toml` records the setting.

## Tool permissions and remote inference

| Backend policy | Adaptive solver access |
| --- | --- |
| `baseline-only` | The selected Baseline backend, plus general-purpose tools for writing and running code. |
| `open` | Available open-source native tools and permitted Python solver interfaces. This is the default. |
| `all` | All available solver interfaces, subject to the installed backends and their licenses. |
| Comma-separated list | Only the listed solver interfaces. For example, `highs,cp-sat,pysat,z3`. |

The policy `baseline-only` controls Adaptive's solver access. Adaptive still runs. Python solver interfaces have separate names.

| Backend | Python interface |
| --- | --- |
| `pysat` | Boolean SAT solving with `python-sat` via `from pysat.solvers import Solver` |
| `cp-sat` | OR-Tools CP-SAT |
| `ortools-scip` | SCIP bundled with OR-Tools |
| `scipy-highs` | SciPy's HiGHS interface |
| `z3` | Z3 |

> [!IMPORTANT]
> `--network off` restricts public network access from Agent tools and disables web search. Codex still uses a remote model service. Model contents, logs, and tool output may enter model context. Use inputs your data-handling policy permits the service to process.

`--network on` enables public network access from tools and web search. A session can record its backend policy as `advisory`. This includes restrictions on solver engines embedded in installed Python wheels, which can rely on prompt instructions. On macOS, an executable outside the allowlist may also be reachable by its absolute path. Consult the recorded environment before relying on a backend policy for isolation.

Adaptive runs from the pinned CPython and wheel set. `rift setup` verifies the locked wheels, builds a single read-only Python environment and checks its dependencies and imports. Every session has `highspy` installed. The backend policy still determines whether Adaptive may use it. Parallel solves share the installed files and keep separate workspaces. If the shared environment is missing or fails the startup checks, rerun `rift setup`. In Adaptive's workspace, scripts can use `python` or `uv run --no-sync`. When `highs` is allowed, Adaptive may call the installed HiGHS CLI and `highspy`. Baseline uses the pinned native library or a verified installation of the same version. [Python lockfile](../uv.lock)

## CPU and memory limits

By default RIFT inherits the host's memory limits. This includes Lean compilation, model binding, export, Replay and solver processes. To set a shared budget on Linux, use `[resources].memory_limit_mib` or `--memory-limit-mib` with a positive integer. RIFT sets `memory.max` on the solve's cgroup and reports a startup error if it cannot enforce a requested limit. The session manifest records the requested limit in MiB. Existing host limits still apply.

Each session uses the read-only `rift-export` installed by `rift setup` under its SHA-256 digest. The run directory can be on a different filesystem. `adaptive/environment.json` records `exporter.mode` as `native`.

On macOS, RIFT passes each thread budget to the corresponding solver and tools. The OS controls CPU placement. On Linux, equal budgets use CPU affinity and a shared CPU quota when a writable cgroup v2 subtree is available.

For unequal budgets on Linux, RIFT requires delegated cgroup v2 CPU and cpuset controllers and enough distinct physical cores sharing one L3 cache. On a systemd host, run a single solve in a delegated scope.

```sh
systemd-run --user --scope --quiet -p Delegate=yes "$(command -v rift)" \
  solve examples/first.mps --baseline-threads 2 --adaptive-threads 6
```

This reserves two cores for the Baseline worker within the solve. Adaptive shares six cores with the controller, Observer, Lean and its child solvers. The total quota is eight cores. Check `resources.lane_cgroups` in `manifest.json` for the effective CPU sets and quotas. When running multiple solves concurrently, assign disjoint CPU sets to the outer scopes.

Run `rift doctor` to check the cgroup path and writability. To get a delegated scope in a user session on systemd 254 or later, start a shell in that scope and set `RIFT_CGROUP_ROOT` inside it. Reapply any required configuration or vendor environment variables in the new shell. [systemd resource delegation](https://systemd.io/CGROUP_DELEGATION/)

```sh
systemd-run --user --pty --collect --same-dir --setenv="PATH=$PATH" \
  --property=Delegate=yes --property=DelegateSubgroup=launcher bash
```

```sh
rift_leaf=$(awk -F: '$1 == 0 {print $3}' /proc/self/cgroup)
export RIFT_CGROUP_ROOT="/sys/fs/cgroup${rift_leaf%/launcher}"
rift doctor
rift solve examples/first.mps --threads 2
```

## Terminal display

In an interactive terminal, `--format text` uses the TUI when enabled. By default, the overview shows both solver lanes and the latest model binding, including the revision and diagnostic. It stays visible with `--no-observer`. Observer reports on solving, modeling and proof progress. The display closes automatically when a verified Adaptive proof ends the run. After other termination reasons, the final state stays on screen until you quit.

| Key | Action |
| --- | --- |
| `1`–`4` or Tab | Browse the overview, Observer reports, Baseline log, and timeline. |
| Esc | Return to the overview. |
| ↑ / ↓, Page Up / Page Down, Home / End, `f` | Browse output or toggle following the latest entry. |
| `t` or `?` | Toggle the theme or show help, respectively. |
| `q` or Ctrl-C | Cancel the active solve or exit the completed view. |

Use `--theme dark` or `--theme light` to set the palette. The default `auto` detects the terminal background and falls back to dark. Use `--language en` or `--language zh` for the interface and Observer reports.

[Installation](installation.md) · [Result semantics](result-semantics.md)
