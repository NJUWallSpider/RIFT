# Installation

Release archives target Apple Silicon on macOS 15 or later and x86-64 on Ubuntu 24.04. Check your architecture with `uname -m`.

| Platform | Architecture | Release archive |
| --- | --- | --- |
| macOS 15+ | `arm64` | `rift-v0.2.0-aarch64-apple-darwin.tar.gz` |
| Ubuntu 24.04 | `x86_64` | `rift-v0.2.0-x86_64-unknown-linux-gnu.tar.gz` |

Get the archive and `SHA256SUMS` from the same [GitHub release](https://github.com/NJUWallSpider/RIFT/releases). To try a development build, download the matching artifact from a successful [Native build and tests run](https://github.com/NJUWallSpider/RIFT/actions/workflows/native.yml), then extract the outer ZIP to get the archive. You can also [build from source](#build-from-source).

## Install the CLI

In the directory containing the release archive, set `rift_target` to your target from the table. If you downloaded `SHA256SUMS`, check that your archive matches before extracting it.

```sh
rift_target=aarch64-apple-darwin
rift_release="rift-v0.2.0-$rift_target"
if [ -f SHA256SUMS ]; then
  grep -F "  $rift_release.tar.gz" SHA256SUMS | shasum -a 256 -c
fi
```

On Linux you can use `sha256sum -c` in place of `shasum -a 256 -c`. The checksum command should report `OK` for the selected archive.

```sh
mkdir -p "$HOME/.local/opt"
tar -xzf "$rift_release.tar.gz" -C "$HOME/.local/opt"
cd "$HOME/.local/opt/$rift_release"
export PATH="$PWD/bin:$PATH"
rift --version
```

Keep the extracted directory together. It contains the CLI, Checker, four solver adapters, prompts, schemas, docs, and the sample model. The version command should print `rift 0.2.0` for the archives listed above.

## Set up runtime dependencies

Install [uv 0.13.12](https://github.com/astral-sh/uv/releases/tag/0.13.12) and put it on `PATH`. Check the version with `uv --version`, then run `rift setup`. The installer uses Bash, curl, tar, and a SHA-256 utility. It checks installed solver versions and verifies downloaded files before caching them. In the interactive setup, use ↑/↓ and Space to select optional components, `P` to inspect Python packages, `Y` to approve, and Esc to exit.

For unattended setup, `rift setup --yes` approves the required downloads, and `rift setup --with scip --yes` includes SCIP. A solve checks the dependencies it needs. `rift verify` checks the Checker dependency, and `rift login` checks the Codex CLI. Both accept `--yes` for download approval. Dependency URLs and digests are pinned, and downloads honor standard proxy environment variables such as `HTTPS_PROXY`. [Dependency manifest](../dependencies.json)

The cache lives under `dependencies/` in the RIFT data directory. Cache paths include the host target and a digest of the dependency manifest. See `rift doctor` for the active path.

## Enable verification

For full v0.2.0 setup install Rustup, a C/C++ toolchain, elan and Git. Linux also requires working user namespaces and bubblewrap. On macOS the platform sandbox is Seatbelt. A full archive carries the checksummed VERIFT sources and skill in `share/verift`. A source checkout can use a sibling `../VERIFT` or `RIFT_VERIFT_SOURCE`. Setup checks the source manifest, installs the locked Python wheels, builds the Rust verifier and Python module, and probes the kernel and solvers. A cold install can fetch the pinned Rust, Lean and Lake dependencies. Use trusted `VERIFT_LEAN_PREFIX` and `VERIFT_PACKAGES` to reuse a prepared Lean environment. Set `COMPARATOR_BWRAP` to the approved executable on restricted Linux systems.

Run `rift doctor` after setup. Without the matching verifier and toolchain, a solve can still finish on native evidence. A candidate report alone cannot finish it. `rift solver-env` lists the resolved libraries and executables. [Verification and migration](verification.md)

## Sign in

Run `rift login` to sign in with ChatGPT. On an SSH or headless host, use `rift login --device-auth` and complete the prompt in a browser on another device. Device-code login must be enabled for your account or workspace. For API authentication, provide `OPENAI_API_KEY` in the environment and run `rift login --with-api-key`. Use the same `RIFT_DATA_DIR` for login and solve if you override the default. RIFT reuses its existing sign-in. [Codex authentication](https://developers.openai.com/codex/auth#login-on-headless-devices)

```sh
rift doctor
rift backends
rift solve examples/first.mps
```

Look for `Authentication authenticated` and versions for the Checker and HiGHS. The example should finish with objective 4. An optional backend appears as unavailable until its requirements are satisfied.

## Solver backends

HiGHS is the default. Install SCIP through `rift setup --with scip`. Obtain Gurobi and COPT directly from their vendors and configure their licenses. RIFT probes those installations at runtime. The release provides the adapter Workers and users supply the commercial SDKs.

| Backend | Version | Explicit shared library override |
| --- | --- | --- |
| `highs` | 1.16.0 | `RIFT_HIGHS_LIBRARY` |
| `scip` | 10.1.0 | `RIFT_SCIP_LIBRARY` |
| `gurobi` | 14.0.0 | `RIFT_GUROBI_LIBRARY` |
| `copt` | 8.0.7 | `RIFT_COPT_LIBRARY` |

Each override takes an absolute path. RIFT tries an explicit path first, then installation locations such as the vendor home, prefixes discovered through `PATH`, and system library directories. Managed backends also use the RIFT cache. The Worker checks the exact version. [Gurobi license setup](https://support.gurobi.com/hc/en-us/articles/360013417211-Where-do-I-place-the-Gurobi-license-file-gurobi-lic) · [COPT license setup](https://guide.coap.online/copt/en-doc/install.html#setting-up-license)

```sh
rift solve examples/first.mps --backend scip
```

## Build from source

Use Rustup with the repository's pinned toolchain, Python 3, a C/C++ toolchain, and the shared GMP and zlib development libraries. On macOS, install the Command Line Tools and run `brew install gmp`. On Ubuntu 24.04, install `build-essential python3 libgmp-dev zlib1g-dev`. [Rust toolchain pin](../rust-toolchain.toml)

The packager requires the matching [VERIFT checkout](https://github.com/NJUWallSpider/VERIFT) in `../VERIFT` or `RIFT_VERIFT_SOURCE`. Its revision is in `scripts/verift-revision`. Both source and skill files are checked individually. To package from a fresh checkout, run the following commands.

```sh
git clone https://github.com/NJUWallSpider/VERIFT.git ../VERIFT
git -C ../VERIFT checkout --detach "$(cat scripts/verift-revision)"
bash scripts/package.sh
```

The script builds the CLI and native Workers, verifies the Checker's shared-library dependencies, generates the Codex protocol schemas, and writes the archive to `dist/`. Install the resulting archive using the same steps above.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| `rift: command not found` | Add the extracted directory's `bin/` to your shell's `PATH`. |
| Missing or incompatible uv | Confirm that `uv --version` reports 0.13.12 and run `rift setup`. |
| Missing or incompatible Codex CLI | Run `rift setup`. If you set `RIFT_CODEX_PATH`, point it to the exact pinned Codex CLI version, 0.172.0. |
| `AUTH_REQUIRED` | Run `rift login` with the same `RIFT_DATA_DIR` as the solve. |
| Checker fails to load | Check that `rift-solchecker` is in the same `bin/` as `rift` and run `rift setup` for GMP. |
| Worker unavailable or library fails to load | Run `rift backends`, then check the backend version, shared library location, and vendor license if applicable. |
| Python setup fails or Bubblewrap reports `RTM_NEWADDR` | Check whether the host permits the Linux namespaces required by Codex and Bubblewrap. On restricted hosts, use a Linux VM that supports the required namespaces. |
