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

[adaptive]
effort = "high"
backends = "open"
network = "off"

[proof]
effort = "high"

[verification]
native = true
cp_sat = true
highs_numeric = false
reuse = "authorized"

[observer]
enabled = true
effort = "low"
start_delay_seconds = 7
min_interval_seconds = 15
max_interval_seconds = 60

[ui]
theme = "auto"
language = "auto"
refresh_hz = 10
enabled = true
```

Set `[resources].threads` to override the default thread count, half of available parallelism rounded down, with a minimum of one. Adaptive uses the Codex default model unless you set `[adaptive].model` or `--model`. Observer prefers an available nano model, then a mini model, then another model selected from the available list. Set `[observer].model` or `--observer-model` to select it explicitly.

Proof inherits the Adaptive model choice unless `[proof].model` is set. It starts alongside Adaptive and shares the solve deadline. The `[verification]` settings authorize host checks. `authorized` can reuse eligible facts and compute missing ones, `only` requires existing solver facts, and `off` disables reuse. Only explicitly enabled numeric HiGHS requests with the approved contract can certify a MIP bound. A checked rational LP certificate remains a kernel result. See [verification](verification.md).

## Common flags

| Flag | Effect |
| --- | --- |
| `--backend highs` | Selects the Baseline solver. The native choices are `highs`, `scip`, `gurobi`, and `copt`. |
| `--time-limit 600` | Sets the solve budget in seconds, including model preparation, Adaptive work, and online checking. Installation and login take place before the clock starts. |
| `--relative-gap 0.001` | Stops when the active gap reaches 0.1% or another termination condition applies. |
| `--threads 4` | Sets the Baseline solver thread count and, on Linux, the per-track CPU allocation. |
| `--agent-backends highs,cp-sat,z3` | Selects the solver interfaces available to Adaptive. |
| `--model` and `--effort` | Select the Adaptive model and reasoning effort. Observer has `--observer-model` and `--observer-effort`. |
| `--no-observer` and `--no-tui` | Disable reporting by Observer or the interactive display, respectively. |
| `--format text\|json\|jsonl` | Selects text output, a final JSON object, or streamed JSON Lines. |
| `--output result.json` | Writes an additional copy of the final JSON result. |

Run `rift solve --help` for the full CLI reference. Both `.mps` and `.mps.gz` inputs are supported. `rift problem.mps` is shorthand for `rift solve problem.mps`.

## Tool permissions and remote inference

| Backend policy | Agent solver access |
| --- | --- |
| `baseline-only` | The selected Baseline backend, plus general-purpose tools for writing and running code. |
| `open` | Available open-source native tools and permitted Python solver interfaces. This is the default. |
| `all` | All available solver interfaces, subject to the installed backends and their licenses. |
| Comma-separated list | Only the listed solver interfaces. For example, `highs,cp-sat,z3`. |

Python solver interfaces have separate names. Use `scipy-highs` for SciPy's HiGHS interface, `cp-sat` for OR-Tools CP-SAT, `ortools-scip` for the SCIP interface bundled with OR-Tools, and `z3` for Z3. The policy `baseline-only` controls agent solver tools. The agents still run.

> [!IMPORTANT]
> `--network off` restricts public network access from Agent tools and disables web search. Codex still uses a remote model service. Both agents may send model contents, logs, and tool output into model context. Proof can read Adaptive’s files, submitted materials and filtered activity. Use inputs your data-handling policy permits the service to process.

`--network on` enables public network access from tools and web search. A session can record its backend policy as `advisory`. This includes restrictions on solver engines embedded in installed Python wheels, which can rely on prompt instructions. On macOS, an executable outside the allowlist may also be reachable by its absolute path. Consult the recorded environment before relying on a backend policy for isolation.

Both agents use the pinned CPython and wheel set in separate environments. RIFT verifies and installs the selected wheel files locally before the solve and makes the environment read-only during it. Scripts can use `python` or `uv run --no-sync`. The HiGHS tools are fixed binaries and Python interfaces. A different native HiGHS build disables shared proof authority for that solve. [Python lockfile](../uv.lock)

## Linux CPU limits

On Linux, RIFT uses CPU affinity to allocate cores to Baseline and a separate set shared by Adaptive, Proof, Observer, Broker tasks and verification workers. If a writable cgroup v2 subtree is available, RIFT also applies a CPU quota to the solve. With affinity alone, no cgroup quota is applied. On macOS, RIFT passes the thread count to the solver without imposing Linux-style resource limits.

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

In an interactive terminal, `--format text` uses the TUI when enabled. The overview shows the primal and dual bounds, the current gap, both solving tracks, Proof progress, and key events. Press `5` to review public Proof messages, Lean checks, reused solver facts, and formal verification separately. This view remains available with `--no-observer` and refreshes independently of Observer reports.

Observer starts after `start_delay_seconds` (default 7). New activity in the Proof research log, draft checks, formal attempts and changes to a proof goal can trigger a report independently of Baseline and Adaptive. When Proof identifies a gap in Adaptive's argument, Observer prioritizes the specific mistake and why the proof strategy needs to change. Updates are grouped during `min_interval_seconds` (default 15) between turns. An idle session triggers a heartbeat after `max_interval_seconds` (default 60). Inference takes additional time. If a verified proof ends the solve while Observer is active, RIFT records the Controller's decision directly without waiting for the next model turn. Reports are saved in `observer/reports.jsonl`. After a solve finishes, the TUI keeps the final state on screen.

| Key | Action |
| --- | --- |
| `1`–`5` or Tab | Browse the overview, Observer reports, Baseline log, timeline, and Proof history. |
| Esc | Return to the overview. |
| ↑ / ↓, Page Up / Page Down, Home / End, `f` | Browse output or toggle following the latest entry. |
| `t` or `?` | Toggle the theme or show help, respectively. |
| `q` or Ctrl-C | Cancel the active solve or exit the completed view. |

Use `--theme dark` or `--theme light` to set the palette. The default `auto` detects the terminal background and falls back to dark. Use `--language en` or `--language zh` for the interface and Observer reports.

[Installation](installation.md) · [Result semantics](result-semantics.md)
