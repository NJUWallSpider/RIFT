# Installation

[Windows with WSL 2](windows.md) · [Windows 中文教程](windows.zh-CN.md) · [Configuration](configuration.md) · [Troubleshooting](#troubleshooting)

Choose **one** route. Both use the same `./rift` commands. If you have the **0.6.0-rc.1** package, unpack it and watch the demo. To run from GitHub, use [main from source](#build-from-source). This release candidate has no GitHub Release. Earlier downloads predate the guided replay.

## Use a local archive

| Host | Archive |
| --- | --- |
| macOS 15+ on Apple Silicon | `rift-v0.6.0-rc.1-aarch64-apple-darwin.tar.gz` |
| Ubuntu 24.04 on x86-64, including the WSL 2 route | `rift-v0.6.0-rc.1-x86_64-unknown-linux-gnu.tar.gz` |

Open a terminal in the folder with your archive and matching `SHA256SUMS`. This block checks the selected file before extracting it. It needs no administrator privileges.

```bash
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
  *) echo "No native archive for this platform" ;;
esac
pkg="rift-v0.6.0-rc.1-$target"
grep -F "  $pkg.tar.gz" SHA256SUMS | shasum -a 256 -c - &&
  tar -xzf "$pkg.tar.gz" && cd "$pkg" && ./rift demo
```

On Ubuntu, use `sha256sum -c -` in place of `shasum -a 256 -c -` if needed. To unpack an archive you just built, run `tar -xzf "$pkg.tar.gz"` and `cd "$pkg"` from `dist/`. Keep the extracted directory intact. Run `./rift --version` to check the build. To use `rift` from any folder in the current terminal, run `export PATH="$PWD/bin:$PATH"` inside the extracted folder.

## Build from source

The source launcher builds what it needs, even for a first visit. Install [Rustup](https://rust-lang.org/tools/install/), Python 3, a C/C++ toolchain and shared GMP and zlib development libraries. The [toolchain file](../rust-toolchain.toml) selects Rust 1.96.0.

- On macOS, install the Command Line Tools with `xcode-select --install` if missing. Use `brew install gmp` for the headers and shared library.
- On Ubuntu 24.04, run `sudo apt update` followed by `sudo apt install -y build-essential git curl ca-certificates python3 libgmp-dev zlib1g-dev bubblewrap`.

```bash
git clone https://github.com/NJUWallSpider/RIFT.git
cd RIFT
./rift demo
```

The first build fetches the Rust toolchain and crates. The demo itself runs offline. `./rift start` also builds the native solver workers. The launcher forwards arguments and preserves the working directory. For a distributable archive, run `bash scripts/package.sh` in the checkout. The script verifies dynamic linking for the Checker, generates Codex protocol schemas, includes third-party notices and writes to `dist/`.

## First solve

**Replay first.** `./rift demo` shows a recorded session without creating a run, installing any solver, signing in or spending inference quota. Press Space to pause, the arrows to move between chapters and Q to leave. Use `./rift demo --no-tui` in a pipe. [All controls](configuration.md#terminal-display)

**System tools for live runs.** On macOS, make sure Git is available through the Command Line Tools. On Ubuntu, run `sudo apt install git curl ca-certificates bubblewrap` after updating the package index. RIFT uses Bash, tar, curl and a SHA-256 utility. Allow enough space for Python, Lean and Mathlib. In particular, a fresh Lean project can occupy about 8 GB in addition to the toolchain.

> [!IMPORTANT]
> Live runs use remote inference and may consume account quota. Model data and tool output can enter the remote context. Check the [data and network settings](configuration.md#tool-permissions-and-remote-inference) before choosing an input.

```bash
./rift start
```

1. Review required downloads and approve them in the terminal. RIFT prepares the native runtime, Python and Lean. A first installation can take several minutes. A retry reuses completed downloads.
2. Sign in if prompted. On SSH, RIFT selects device login for a new sign-in. Use `./rift start --device-auth` to request the same flow locally.
3. RIFT solves the bundled [first.mps](../examples/first.mps), whose optimum is **4**. On the finished dashboard, press Q to display the path to `result.json`. Use `./rift start --no-tui` for a text summary.

To solve your own file from the first launch, run `./rift start "path/to/problem.mps.gz"`. Once ready, `./rift solve` offers [all configuration options](configuration.md). Plain `./rift` prints the available entry points. It performs no installation.

## Set up runtime dependencies

To keep preparation, sign-in and solving separate, run the following in the archive or checkout.

```bash
./rift setup
./rift login
./rift doctor
./rift solve examples/first.mps
```

A stable [uv](https://github.com/astral-sh/uv) in **`>=0.11.23,<0.15.0`** on `PATH` works directly. If it is missing or incompatible, setup offers a checksum-verified copy in RIFT's cache. The fallback is a specific verified download. Any compatible local version takes precedence. This selection leaves system tools, shell startup files, the Python interpreter version and all 22 locked wheels unchanged. Setup can also install a private copy of elan if Lake is unavailable. [Dependency manifest](../dependencies.json) · [Python lock](../uv.lock)

In `./rift setup`, use ↑/↓ and Space to select optional components, P to inspect Python packages, Y to approve and Esc to cancel. `./rift setup --yes` approves the required downloads. `./rift setup --with scip --yes` includes SCIP. For automation, `./rift start --yes --no-tui` still needs a signed-in profile. Download approval never signs you in.

Downloads honor standard proxy environment variables such as `HTTPS_PROXY`. Cache paths include the target and dependency manifest digest. Run `./rift doctor` to inspect the active paths. Examples below use `rift` on `PATH`. From a checkout or an unpacked folder you can always use `./rift`.

## Prepare Python

`rift setup` builds one read-only Python environment including `highspy` at `venv/` under the platform and dependency manifest directory. Run setup after upgrading from per-session environments or changing the dependency lock. The environment uses absolute interpreter paths, so rerun setup if you move the data directory. The solve command checks the shared environment and never installs Python packages.

## Prepare Lean

`rift setup` prepares Lean 4.36.0 and the pinned Mathlib cache through elan and Lake. It builds the RIFT library and native `rift-export`, then compiles, links, loads and exports a small test model. Allow several GB under `lean/4.36.0` in the RIFT data directory.

Run `rift setup` again after updating the Lean sources or exporter. A solve checks that the installation is complete and matches the executable before starting either lane. A missing or incompatible component stops startup. During a run, native compilation or loading errors fail the affected binding or solver request and appear in the diagnostics.

On Linux the isolated binding process requires `/usr/bin/bwrap` from the `bubblewrap` package and permission to create a user namespace. On macOS it uses `/usr/bin/sandbox-exec`. If the platform cannot isolate the submitted Lean code, binding reports a failure. [Run the modeling tests](modeling.md#run-the-integration-tests)

For a custom toolchain, set `RIFT_LEAN_PREFIX` to the Lean 4.36.0 directory containing `bin/lean`, `bin/leanc`, Clang and LLD. If set, `RIFT_MATHLIB_PACKAGES` must resolve to the setup project's `.lake/packages` directory.

## Sign in

Run `rift login` to sign in with ChatGPT. On an SSH or headless host, use `rift login --device-auth` and complete the prompt in a browser on another device. Device-code login must be enabled for your account or workspace. For API authentication, provide `OPENAI_API_KEY` in the environment and run `rift login --with-api-key`. Use the same `RIFT_DATA_DIR` for login and solve if you override the default. RIFT reuses its existing sign-in. [Codex authentication](https://developers.openai.com/codex/auth#login-on-headless-devices)

```sh
rift doctor
rift backends
rift solve examples/first.mps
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
rift solve examples/first.mps --backend scip
```

## Troubleshooting

| Symptom | What to do |
| --- | --- |
| `rift: command not found` | From the archive root use `./rift`, or add its `bin/` to `PATH`. |
| Missing or incompatible uv | Run `./rift setup`. It offers a private compatible build. `./rift doctor` shows the selected executable and version. |
| Missing or incompatible Codex CLI | Run `./rift setup`. If overriding `RIFT_CODEX_PATH`, use the manifest version, 0.180.0. |
| `AUTH_REQUIRED` | In a terminal, use `./rift login` or `./rift login --device-auth` with the same `RIFT_DATA_DIR`. |
| Missing model file | Quote paths with spaces. For Windows paths see [WSL 2](windows.md). |
| Missing Worker or Checker | Keep the full package together. In a checkout use `./rift start` to build the workers and confirm their availability with `./rift backends`. |
| Lean setup stops | Check disk space and access to GitHub and the Mathlib cache. Retry `./rift setup` to resume. |
| Bubblewrap cannot create namespaces | Verify the Linux host allows unprivileged user namespaces. A permitted Ubuntu host can run the same archive. |
