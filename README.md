# RIFT

RIFT runs a native LP/MILP solver and a Codex session against the same frozen MPS model. A deterministic controller checks solutions in the original variable space, combines bounds with explicit provenance, and records its decisions for replay.

The [v0.1 engineering specification](https://chatgpt.com/s/t_6b0d6d7c89ec8191873505749c57e566) describes the runtime, security policies, and release requirements.

## Run RIFT

RIFT supports Apple Silicon macOS and x86-64 GNU/Linux. Put the extracted
release's `bin` directory on your `PATH` and keep the adjacent `lib` directory
with it. The release includes HiGHS. Install Codex CLI 0.172.0 separately.

```sh
rift doctor
rift login
rift problem.mps --backend highs --threads 4 --memory-mib 4096 --time-limit 600
```

The first interactive solve can open Codex login automatically. RIFT uses its
own private Codex configuration and accepts `rift login --device-auth` for a
remote terminal. A noninteractive solve with missing credentials reports
`AUTH_REQUIRED`. Offline tool settings still allow Codex to contact its model
service. Standard host proxy settings are used by that service client.

The baseline solver runs in its own process and publishes logs and candidates.
The adaptive lane can use approved local tools and submit claims through the
controller. When solving continues past seven seconds, the observer summarizes
read-only progress. The terminal supports `--theme auto`, `dark`, and `light`.

The controller checks each primal assignment against the frozen original MPS.
Use `--no-trust-agent` to require baseline support for dual-bound and conclusion
decisions. `result.json` records the source and trust of the bounds and the
evidence used to stop. The end-to-end time budget includes model preparation
and verification. CPU, memory, disk, token, and relative gap options are shown
by `rift solve --help`.

## Headless runs and replay

```sh
rift solve problem.mps --profile research --no-observer --no-tui \
    --threads 4 --time-limit 3600 --relative-gap 1e-4 --format json
rift solve problem.mps --no-tui --format jsonl
rift replay /path/to/runs/session-id --speed 4
rift replay /path/to/runs/session-id --json
rift verify /path/to/model.mps /path/to/solution.json
```

Headless JSONL includes claim acceptance, provenance and the persisted result.
If the reader stalls, the live stream can be truncated. The saved journal and
result remain complete.
Sessions include `manifest.json`, `config.toml`, `events.jsonl`, `result.json`,
the frozen model, and retained solutions. The manifest records the BLAKE3
hashes of the worker and its loaded solver library. Sessions live under
`RIFT_DATA_DIR/runs`, which defaults to the platform's per-user RIFT data
directory. Set `RIFT_CONFIG_FILE` to use a particular TOML file, or run
`rift config show` to inspect the settings. Explicit flags override settings for a run.

Replay validates recorded controller effects using the original timestamps.
In a terminal, use Space to pause and resume, the arrow keys to step between
events, and `+` or `-` to change speed. `--from-event` opens a particular event
paused. Noninteractive replay prints the rebuilt JSON result.

Use `rift benchmark summarize <session-directory>...` to count completed
benchmark runs. The command replays each journal and reports separate counts for
agent-reported, solver-reported, and independently verified conclusions. A
verified feasible solution paired with a reported dual bound retains the
provenance of the dual bound. Time limits and other runs without a mathematical
conclusion have their own count.

## Adaptive environment

| Profile | Solver tools | Network and packages |
| --- | --- | --- |
| `research` | Selected baseline only | Offline |
| `open` | Installed open-source backends | Offline |
| `performance` | Installed, authorized backends | Configured by the user |

`--agent-backends` also accepts a comma-separated allowlist. `--highs-source`
freezes the bundled HiGHS sources into a read-only session reference. Set
`RIFT_HIGHS_SOURCE` to use a different source tree. The manifest records the
source version and hash. The adaptive lane can copy the source into its
workspace and build the copy. On macOS, this option exposes installed CMake
and Ninja executables in the session's tool directory.

The release includes a locked offline wheelhouse for system CPython 3.9 on
Apple Silicon macOS and CPython 3.12 on x86-64 GNU/Linux. RIFT selects the catalog
for the system Python version and freezes the wheels authorized for that session.
The manifest records the effective catalog hash. `rift package install` installs
the requested package and its dependencies from those approved, hash-checked
wheels. `--network packages-only` keeps public network access disabled.

To use another Python version or package set, put a platform-compatible wheelhouse
in the per-user RIFT `wheelhouse` directory or set `RIFT_WHEELHOUSE` to its path.

```sh
python3 -m pip download --only-binary=:all: --dest /path/to/wheelhouse mpmath==1.3.0
rift package index /path/to/wheelhouse > /path/to/wheelhouse/packages.lock
```

`rift doctor` probes file permissions, offline TCP access, and the report
socket using a temporary fixture. On macOS it checks that a neighboring Unix
socket is denied. It also tests launching a binary at an ungranted path.
The pinned macOS sandbox restricts file access and RIFT restricts
the tool PATH. Execution by absolute path can succeed for standalone binaries
on this platform, so backend policy is recorded as advisory. Online sessions
also record backend policy as advisory.

On Linux, the adaptive workspace sees individual approved system commands
and the libraries they use. Python uses the system standard library and
packages installed from the session's catalog or workspace.

Linux hard CPU and memory enforcement uses a delegated cgroup v2 subtree with
the `cpu`, `memory`, and `pids` controllers. Use `RIFT_CGROUP_ROOT` to name the
delegated subtree or `--resource-mode best-effort` to select measured limits.
macOS uses best-effort process-tree measurement. The file and network probes
still gate adaptive startup on both platforms.

On Linux the Codex sandbox blocks direct connections to host Unix sockets.
`rift report` writes a complete request to a private session mailbox, and a
trusted relay forwards it to the controller's Unix socket. Only the adaptive
lane can write requests. The reply directory is read-only in its sandbox.

## Native backends

The default worker target is HiGHS. Build the open and commercial adapters with their Cargo features and configure their dynamic library locations as needed.

```sh
cargo build --locked -p rift -p rift-workers --features rift-workers/scip,rift-workers/gurobi,rift-workers/copt
target/debug/rift backends
```

| Worker | SDK library override |
| --- | --- |
| HiGHS | RIFT_HIGHS_LIBRARY |
| SCIP | RIFT_SCIP_LIBRARY |
| Gurobi | RIFT_GUROBI_LIBRARY |
| COPT | RIFT_COPT_LIBRARY |

Each override takes an absolute library path. Install commercial SDKs under your own license. To use a dedicated COPT license directory, set COPT_LICENSE_DIR to that directory. [COPT installation guide](https://guide.coap.online/copt/en-doc/install.html)

Run the installed SDK checks with the following command.

```sh
cargo test --locked -p rift --test native -- --ignored --nocapture
```

## Mathematical core

The core crate is solver-independent and can be built and tested on its own.

```sh
cargo test --locked -p rift-core
```

To exercise the parser on the official 240-instance benchmark, extract the MPS files from the benchmark archive and point the regression test at those files and the v2 instance list. [MIPLIB 2017 downloads](https://miplib.zib.de/download.html)

```sh
RIFT_MIPLIB_DIR=/path/to/instances \
RIFT_MIPLIB_SET=/path/to/benchmark-v2.test \
cargo test --release --locked -p rift-core --test miplib -- --ignored
```

## Build release archives

Use Rust 1.96.0, CMake, Python 3, Codex CLI 0.172.0 and the official HiGHS
1.15.1 source. Run on each target architecture.

```sh
cargo test --locked --workspace --all-features
bash scripts/package.sh /path/to/HiGHS-1.15.1
```

The archive under `dist` contains `rift`, the HiGHS worker, CLI, library and
source, the platform wheelhouse, prompts, schemas and license notices.
Packaging fetches the pinned PyPI wheels and verifies their SHA-256 digests.
Set `RIFT_WHEEL_CACHE` to reuse a populated cache. Build the optional workers
separately for the SDKs you have installed. [HiGHS source release](https://github.com/ERGO-Code/HiGHS/releases/tag/v1.15.1)
