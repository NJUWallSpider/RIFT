# Install, update and uninstall RIFT

[简体中文](installation.zh-CN.md) · [Uninstall](#uninstall) · [Windows with WSL 2](windows.md) · [Windows 中文教程](windows.zh-CN.md) · [Configuration](configuration.md) · [Troubleshooting](#troubleshooting)

In Bash or Zsh, run this once from an unpacked **0.7.0** archive or a [checkout with build tools](#build-from-source).

```bash
source ./install.sh
```

The installer copies the CLI, four solver workers and the solution checker to `~/.local/opt/rift/bin` for your account. No `sudo` is needed. The command works immediately and in new terminals. You can move or delete the extracted archive afterwards.

```bash
cd ~
command -v rift
rift --version
rift demo
```

Expect the program under `~/.local/opt/rift/bin/rift`. Get the [v0.7.0 binaries and SHA256SUMS](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.7.0) or build from source.

## Use a local archive

| Host | Archive |
| --- | --- |
| macOS 15+ on Apple Silicon | [`rift-v0.7.0-aarch64-apple-darwin.tar.gz`](https://github.com/NJUWallSpider/RIFT/releases/download/v0.7.0/rift-v0.7.0-aarch64-apple-darwin.tar.gz) |
| Ubuntu 24.04 on x86-64, including the WSL 2 route | [`rift-v0.7.0-x86_64-unknown-linux-gnu.tar.gz`](https://github.com/NJUWallSpider/RIFT/releases/download/v0.7.0/rift-v0.7.0-x86_64-unknown-linux-gnu.tar.gz) |

Open a terminal in the folder with your archive and matching `SHA256SUMS`. This block checks the selected file before extracting it. It needs no administrator privileges.

```bash
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
  *) echo "No native archive for this platform" ;;
esac
pkg="rift-v0.7.0-$target"
grep -F "  $pkg.tar.gz" SHA256SUMS | shasum -a 256 -c - &&
  tar -xzf "$pkg.tar.gz" && cd "$pkg" && source ./install.sh
```

On Ubuntu, use `sha256sum -c -` in place of `shasum -a 256 -c -` if needed. To unpack an archive you just built, run `tar -xzf "$pkg.tar.gz"` and `cd "$pkg"` from `dist/`. Then run `source ./install.sh`.

## Build from source

Install [Rustup](https://rust-lang.org/tools/install/), Python 3, a C/C++ toolchain and shared GMP and zlib development libraries. The [toolchain file](../rust-toolchain.toml) selects Rust 1.96.0.

- On macOS, install the Command Line Tools with `xcode-select --install` if missing. Use `brew install gmp` for the headers and shared library.
- On Ubuntu 24.04, run `sudo apt update` followed by `sudo apt install -y build-essential git curl ca-certificates python3 libgmp-dev zlib1g-dev bubblewrap`.

```bash
git clone https://github.com/NJUWallSpider/RIFT.git
cd RIFT
source ./install.sh
```

The first build fetches the Rust toolchain and crates and builds all six programs. For a distributable archive, run `bash scripts/package.sh` in the checkout. The script verifies dynamic linking for the Checker, generates Codex protocol schemas, includes third-party notices and writes to `dist/`.

## Shell setup

Sourcing the installer activates the command in the current terminal. If you use `bash ./install.sh` instead, open a new terminal afterwards or run `export PATH="$HOME/.local/opt/rift/bin:$PATH"`.

The installer adds one tagged PATH block per startup file. Zsh uses `~/.zshrc` or the file in an absolute `ZDOTDIR`. Bash uses `~/.bashrc` and the first login file in effect (`~/.bash_profile`, `~/.bash_login` or `~/.profile`). If you manage PATH yourself, run `bash ./install.sh --no-modify-path` and add the directory in your shell. Other shells require manual configuration.

## Update

Wait for live runs to finish. In the new archive or updated checkout, run the installer again. It replaces the programs without duplicating the PATH entries. The next `rift start` checks for changes to runtime dependencies.

```bash
source ./install.sh
rift --version
```

## Uninstall

To sign out as well, run `rift logout` first. From any directory, run the following command.

```bash
rift uninstall
```

This removes the six programs and the PATH entries the installer added. Sign-in, settings, downloaded tools and run history stay in the [data and configuration directories](configuration.md#paths-and-defaults). Open a new terminal and run `type -a rift` to check for older installations. Earlier manual installs and any PATH entries you added yourself remain under your control.

## First solve

**Replay first.** `rift demo` shows a recorded session without creating a run, installing any solver, signing in or spending inference quota. Press Space to pause, the arrows to move between chapters and Q to leave. Use `rift demo --no-tui` in a pipe. [All controls](configuration.md#terminal-display)

**System tools for live runs.** On macOS, make sure Git is available through the Command Line Tools. On Ubuntu, run `sudo apt install git curl ca-certificates bubblewrap` after updating the package index. RIFT uses Bash, tar, curl and a SHA-256 utility. The initial Lean project uses about 2–2.3 GB on disk. Allow another 3.3 GB for the Lean toolchain, plus space for Python, solvers and temporary downloads.

> [!IMPORTANT]
> Live runs use remote inference and may consume account quota. Model data and tool output can enter the remote context. Check the [data and network settings](configuration.md#tool-permissions-and-remote-inference) before choosing an input.

```bash
rift start
```

1. Review required downloads and approve them in the terminal. RIFT prepares the native runtime, Python and Lean. A first installation can take several minutes. A retry reuses completed downloads.
2. Sign in if prompted. On SSH and WSL, RIFT selects device login for a new sign-in. Use `rift start --device-auth` to request the same flow locally.
3. RIFT solves the bundled [first.mps](../examples/first.mps), whose optimum is **4**. On the finished dashboard, press Q to display the path to `result.json`. Use `rift start --no-tui` for a text summary.

To solve your own file from the first launch, run `rift start "path/to/problem.mps.gz"`. Once ready, `rift solve` offers [all configuration options](configuration.md). Plain `rift` prints the available entry points. It performs no installation.

## Local preflight

```bash
rift start "My model.mps.gz" --time-limit 300 --plan
rift doctor
rift doctor --strict --format json
```

`--plan` and `start` use the same effective settings and download list. The preview checks paths and local installations without downloading files, touching the login profile or creating a run. It does not parse the model or test a remote service. Remove `--plan` to continue. `--yes` approves downloads only. If the cache changes while you review a prompt, RIFT asks before fetching additional components. After an interruption, rerun the original command to reuse completed components.

The default checks include the worker, MIPLIB checker, shared Python environment, Codex CLI, login, Lean compiler, exporter, RIFT library and Mathlib roots. The Baseline worker and the commands available to Adaptive are independent. `--no-baseline` omits the worker. An open tool policy still enables the HiGHS CLI. Comparison runs with `--no-verify` skip Lean setup on `start` and can stop on unproved claims. `setup` always prepares the standard verified environment.

`doctor` reads the active configuration. It checks local login status without starting a login. It cannot establish quota, service availability or commercial license validity. Linux affinity and cgroup checks are read-only. RIFT enforces requested limits at launch. A missing optional solver has no effect on default readiness.

The report normally exits 0. `--strict` returns 1 when a required check fails, including an invalid configuration. Invalid CLI usage returns 2. JSON version 1 contains `schema_version`, `platform`, `ready` and `checks`. Each check has a stable `id`, `required` flag, `status` (`ready`, `unavailable` or `invalid`), descriptive `detail` and a nullable `remedy`. Match IDs and statuses in scripts. Human text and paths can vary by system and language.

## Recover a run

Use the same `RIFT_DATA_DIR` from any terminal. Replace `76938b23` with an ID from the list. A unique prefix of at least four characters, a full UUID or a path like `./saved-run` works. The displayed prefix grows when two IDs collide.

```bash
rift runs list --limit 10
rift runs show 76938b23
rift runs show 76938b23 --format json > copy.json
rift verify "My model.mps.gz" --run 76938b23
```

The list reads `manifest.json` and `result.json`, never the event history. It sorts by UTC start time. Older runs use the labeled result modification time. Directories without a result use the available start or directory modification time. A held run lock means the process is active. With no result or lock, RIFT reports an incomplete record. Corrupt or unsupported records keep their own diagnostic. Listing and viewing are offline and read-only. They display saved decisions without rerunning any agent, solver or proof.

`runs list --format json` returns a version 1 object with `runs`, each including `state`, `timestamp_ms` (Unix milliseconds), `timestamp_source`, `session_id`, `model_name`, `status`, `primal_bound`, `trust` and `diagnostic`. `runs show ID --format json` emits the original result bytes for v3 or v4. Redirect to a new file, never to the source. Details include the saved configuration, token counts and proof evidence when available.

`verify MODEL --run ID` matches the raw model and solution BLAKE3 digests before asking MIPLIB to check the same bytes. Recompressing a gzip file can change its identity. Use the original file, or the retained `input/model.mps[.gz]` if you chose `--keep-input`. The command checks only feasibility and objective. The separate `rift verify MODEL SOL` form also remains available. A first verification may request a GMP download. [Trust levels](result-semantics.md#trust-levels)

`rift storage` reports logical file sizes under the active data directory. `rift storage --source .` in a checkout also covers `target/`, `lean/.lake/`, `dist/` and `reports/`. Both accept `--format json`. The scan skips symlinks, counts a hard-linked file once and leaves profiles and files unchanged. Run evidence and workspace logs may contain model data. Uninstalling keeps these directories.

## Set up runtime dependencies

To keep preparation, sign-in and solving separate, run the following in your model directory with your own filename.

```bash
rift setup
rift login
rift doctor
rift solve model.mps
```

A stable [uv](https://github.com/astral-sh/uv) in **`>=0.11.23,<0.15.0`** on `PATH` works directly. If it is missing or incompatible, setup offers a checksum-verified copy in RIFT's cache. The fallback is a specific verified download. Any compatible local version takes precedence. This selection leaves system tools, shell startup files, the Python interpreter version and all 22 locked wheels unchanged. Setup can also install a private copy of elan if Lake is unavailable. [Dependency manifest](../dependencies.json) · [Python lock](../uv.lock)

In `rift setup`, use ↑/↓ and Space to select optional components, P to inspect Python packages, Y to approve and Esc to cancel. `rift setup --yes` approves the required downloads. `rift setup --with scip --yes` includes SCIP. For automation, `rift start --yes --no-tui` still needs a signed-in profile. Download approval never signs you in.

Downloads honor standard proxy environment variables such as `HTTPS_PROXY`. Cache paths include the target and dependency manifest digest. Run `rift doctor` to inspect the active paths.

Running `rift verify` on a fresh profile may prompt for GMP. Run `rift setup` first if you need to check solutions in a noninteractive session.

## Prepare Python

`rift setup` builds one read-only Python environment including `highspy` at `venv/` under the platform and dependency manifest directory. Run setup after upgrading from per-session environments or changing the dependency lock. The environment uses absolute interpreter paths, so rerun setup if you move the data directory. The solve command checks the shared environment and never installs Python packages.

## Prepare Lean

`rift setup` prepares Lean 4.36.0 and the pinned Mathlib cache through elan and Lake. It builds the RIFT library and native `rift-export`, then compiles, links, loads and exports a small test model. The [20 selected Mathlib imports](../lean/mathlib-roots) and their dependencies cover 873 modules at the pinned revision. A previous full installation stays usable.

Use precise imports such as `import Mathlib.Tactic.Linarith`. The Adaptive `lean` command and model binding ask the host to build missing Mathlib modules from pinned local sources, offline, within the solve budget. Builds share a lock and persist across runs. Importing `Mathlib` or `Mathlib.Tactic` can add thousands of modules.

During the solve, the dashboard distinguishes waiting for the shared build lock from compiling a module. Both count against the time budget. See `tools/imports.log` in the run directory for build diagnostics.

After saving a result, RIFT delivers the text or JSON summary or attempts the final JSONL event before fetching missing prebuilt artifacts. When modules are pending, stderr announces the refresh. Its subprocess has a 120-second timeout. A script that reads until EOF or waits for process exit may still wait for maintenance. Set `RIFT_MATHLIB_POSTFETCH=0` before the run to skip the download. Cancelled runs skip refresh. Interrupting maintenance leaves the saved decision and solve exit code intact.

Run `rift setup` again after updating the Lean sources or exporter. A solve checks that the installation is complete and matches the executable before starting either lane. A missing or incompatible component stops startup. During a run, native compilation or loading errors fail the affected binding or solver request and appear in the diagnostics.

On Linux, isolated binding and local builds require Bubblewrap and permission to create a user namespace. The default is `/usr/bin/bwrap`. For an administrator-provided installation, set `RIFT_BWRAP` to its absolute path. On macOS it uses `/usr/bin/sandbox-exec`. If the platform cannot isolate the submitted Lean code, binding reports a failure. [Run the modeling tests](modeling.md#run-the-integration-tests)

For a custom toolchain, set `RIFT_LEAN_PREFIX` to the Lean 4.36.0 directory containing `bin/lean`, `bin/leanc`, Clang and LLD. If set, `RIFT_MATHLIB_PACKAGES` must resolve to the setup project's `.lake/packages` directory.

## Sign in

Run `rift login` to sign in with ChatGPT. On an SSH or headless host, use `rift login --device-auth` and complete the prompt in a browser on another device. Device-code login must be enabled for your account or workspace. For API authentication, provide `OPENAI_API_KEY` in the environment and run `rift login --with-api-key`. Use the same `RIFT_DATA_DIR` for login and solve if you override the default. RIFT reuses its existing sign-in. [Codex authentication](https://developers.openai.com/codex/auth#login-on-headless-devices)

```sh
rift doctor
rift backends
rift start
```

Look for `Authentication authenticated` and versions for the Checker and HiGHS. The example should finish with objective 4. An optional backend appears as unavailable until its requirements are satisfied.

## Solver backends

HiGHS is the default. Install SCIP through `rift setup --with scip`. Obtain Gurobi and COPT directly from their vendors and configure their licenses. RIFT probes those installations at runtime. The package provides the adapter Workers and users supply the commercial SDKs.

| Backend | Version | Explicit shared library override |
| --- | --- | --- |
| `highs` | 1.16.1 | `RIFT_HIGHS_LIBRARY` |
| `scip` | 10.1.0 | `RIFT_SCIP_LIBRARY` |
| `gurobi` | 14.0.0 | `RIFT_GUROBI_LIBRARY` |
| `copt` | 8.0.7 | `RIFT_COPT_LIBRARY` |

Each override takes an absolute path. RIFT tries an explicit path first, then installation locations such as the vendor home, prefixes discovered through `PATH`, and system library directories. Managed backends also use the RIFT cache. The Worker checks the exact version. [Gurobi license setup](https://support.gurobi.com/hc/en-us/articles/360013417211-Where-do-I-place-the-Gurobi-license-file-gurobi-lic) · [COPT license setup](https://guide.coap.online/copt/en-doc/install.html#setting-up-license)

```sh
rift solve model.mps --backend scip
```

## Troubleshooting

| Symptom | What to do |
| --- | --- |
| `rift: command not found` | Open a new terminal or follow [Shell setup](#shell-setup). Use `type -a rift` to check which version has priority. |
| Missing or incompatible uv | Run `rift setup`. It offers a private compatible build. `rift doctor` shows the selected executable and version. |
| Missing or incompatible Codex CLI | Run `rift setup`. If overriding `RIFT_CODEX_PATH`, use the manifest version, 0.180.0. |
| `AUTH_REQUIRED` | In a terminal, use `rift login` or `rift login --device-auth` with the same `RIFT_DATA_DIR`. |
| Missing model file | Quote paths with spaces. For Windows paths see [WSL 2](windows.md). |
| Missing Worker or Checker | Run `source ./install.sh` again in the extracted package or checkout. Check `rift backends`. |
| Lean setup stops | Check disk space and access to GitHub and the Mathlib cache. Retry `rift setup` to resume. |
| Bubblewrap cannot create namespaces | Verify the Linux host allows unprivileged user namespaces. A permitted Ubuntu host can run the same archive. |
