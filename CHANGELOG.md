# Changelog

## [Unreleased]

## [0.7.1]

- Follow the best checked solution, usable lower or upper bound, goal-specific wait time and latest progress at 80×24 or 40×12. The dashboard distinguishes a blocked agent, a resume request, a pending submission and independent replay. Press **5** for evidence, full paths and import logs. This works with Observer off.
- During a solve, **Q** asks for confirmation while work continues. Press **Enter** to stop or **Esc** to continue. Ctrl+C and SIGTERM still request an immediate stop. Replays and saved screens close with **Q**. Accepted Lean proofs and confirmed stops return to a copyable summary automatically.
- The terminal distinguishes the decision from successful result storage. Reopen the run with the printed `rift runs show ID` command. Missing token measurements display as unknown.
- Text and JSON are flushed and the final JSONL event is attempted before optional Mathlib cache refresh. Readers waiting for EOF may still wait for maintenance. Set `RIFT_MATHLIB_POSTFETCH=0` to skip it. A timeout or maintenance failure leaves the saved decision unchanged.

No migration is required for v3 or v4 results. To roll back, reinstall [v0.7.0](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.7.0). Its running dashboard cancels immediately on **Q**.

[Install or upgrade RIFT](https://github.com/NJUWallSpider/RIFT/blob/v0.7.1/docs/installation.md) · [Windows via WSL 2](https://github.com/NJUWallSpider/RIFT/blob/v0.7.1/docs/windows.md) · [中文安装指南](https://github.com/NJUWallSpider/RIFT/blob/v0.7.1/docs/installation.zh-CN.md)

## [0.7.0]

- Preview effective settings and downloads with `rift start --plan`. Check local readiness in English or Chinese with `rift doctor`. For scripts, `rift doctor --strict --format json` returns 1 when required components are unavailable. The check does not establish remote quota.
- `rift start --no-baseline` and `rift solve MODEL --no-baseline` run Adaptive without starting a Baseline worker or injecting solutions. Candidate checks and default Lean verification still apply. The backend policy independently controls Adaptive's tools. Use `--no-verify` only for unproved comparisons.
- Find results offline with `rift runs list` and `rift runs show ID`. Recheck a candidate with `rift verify MODEL --run ID`, using the exact original model bytes. This checks feasibility and objective only. Inspect local files with `rift storage`. All these readers leave saved evidence unchanged.
- The packaged [batch example](https://github.com/NJUWallSpider/RIFT/blob/v0.7.0/examples/read-results.py) distinguishes timeouts with and without a checked solution and excludes unproved gaps from target counts.

**Compatibility.** Two-lane results remain v3. Adaptive-only results and manifests use v4, with a disabled Baseline and no native exit. The worker and report protocols remain v3. [Schema and migration notes](https://github.com/NJUWallSpider/RIFT/blob/v0.7.0/schemas/README.md). Existing runs need no conversion. To roll back, remove `solver.no_baseline` from your config, keep v4 records for a compatible reader, and reinstall [v0.6.2](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.6.2).

[Install or upgrade RIFT](https://github.com/NJUWallSpider/RIFT/blob/v0.7.0/docs/installation.md) · [Windows via WSL 2](https://github.com/NJUWallSpider/RIFT/blob/v0.7.0/docs/windows.md) · [中文安装指南](https://github.com/NJUWallSpider/RIFT/blob/v0.7.0/docs/installation.zh-CN.md)

## [0.6.2]

- The dashboard, Observer and terminal summary distinguish an unverified Agent report from the bound and gap that can support a decision. The controller and the v3 JSON fields retain their previous semantics.
- RIFT checks `--output` before starting a solve. When the optional copy fails later, a saved primary result still reaches text, JSON and JSONL readers. Use the recovery path on stderr. Export failures return 1 unless cancellation (130) or a solver error or conflict (2) takes precedence.
- Use `--language zh` or `--language en` for preparation, download review, sign-in and the final summary. Copy the solution and result paths directly from the terminal. The Lean guide and Adaptive instructions stay in English.
- On Linux, shared Codex installations reached through a symlink now resolve to the executable used by the sandbox. An explicit library path to the managed HiGHS SDK keeps the standalone CLI available to Adaptive on macOS.

Existing v3 runs and settings need no migration. To roll back, install the [v0.6.1 archive](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.6.1) for your platform. It lacks the export recovery described above.

[Install or upgrade RIFT](https://github.com/NJUWallSpider/RIFT/blob/v0.6.2/docs/installation.md) · [Windows via WSL 2](https://github.com/NJUWallSpider/RIFT/blob/v0.6.2/docs/windows.md) · [中文安装指南](https://github.com/NJUWallSpider/RIFT/blob/v0.6.2/docs/installation.zh-CN.md)

## [0.6.1]

- A fresh install now prepares 873 Mathlib modules. On Apple Silicon, the Lean project used about 2.05 GB in a clean setup, down from 8.39 GB. The Lean toolchain is separate.
- Adaptive compilation and model binding can request additional Mathlib modules. RIFT builds them offline from pinned sources and reuses them across runs. After saving the result, RIFT can fetch cached artifacts for unfinished builds. Set `RIFT_MATHLIB_POSTFETCH=0` to disable that download.
- The Adaptive prompt and Lean guide recommend precise imports to keep proof construction fast.
- Use the Lean toolchain’s own linker stubs on macOS for compatibility with newer SDKs. Linux users with an administrator-provided Bubblewrap installation can set `RIFT_BWRAP` to its absolute path.

[Install or upgrade RIFT](https://github.com/NJUWallSpider/RIFT/blob/v0.6.1/docs/installation.md) · [Windows via WSL 2](https://github.com/NJUWallSpider/RIFT/blob/v0.6.1/docs/windows.md) · [中文安装指南](https://github.com/NJUWallSpider/RIFT/blob/v0.6.1/docs/installation.zh-CN.md)

## [0.6.0]

- Follow the recorded `markshare2` solve with `rift demo`. It works offline in English and Chinese, with step controls and a proof timeline.
- Install once with `source ./install.sh`, then use `rift start` from any directory. Apple Silicon macOS and x86-64 Linux packages include the CLI, checker and four workers. Windows users can use Ubuntu on WSL 2.
- Use English for Adaptive and the Lean proof guide. The dashboard and Observer support English and Chinese.
- Share the Python environment and release temporary input snapshots by default. Use `--keep-input` to archive a model.

- Let HiGHS continue after warning about matrix entries at its small-coefficient tolerance. Keep checking candidate solutions against the original input.
- Report Baseline cancellation correctly when a pending claim reaches the controller during finalization.

## [0.6.0-rc.4]

- Use English throughout Adaptive, including goals, feedback, recovery messages and the Lean proof guide. The dashboard and Observer still support English and Chinese.

## [0.6.0-rc.3]

- Keep frozen MPS snapshots only during a solve by default. Use `--keep-input` with `start` or `solve` to archive an input.
- Retain model identity, dimensions and results while releasing temporary comparison data, executable copies and compiled RIFT library files.

## [0.6.0-rc.2]

- Install once from a release archive or source with `source ./install.sh`. Run `rift` from any directory in the current terminal and future Bash or Zsh sessions.
- Update by running the new installer. Use `rift uninstall` to remove the CLI and its PATH entries while preserving sign-in, settings, cached tools and runs.
- Add installation, upgrade and removal instructions for macOS, Linux and Windows via WSL 2 in English and Chinese.

## [0.6.0-rc.1]

- Follow a recorded `markshare2` solve with `rift demo`, including a bilingual guide, chapter navigation, playback speed and text output. The replay runs offline without an account.
- Use one dashboard for live and recorded runs. Compare bound history, gap, solver activity and resource budgets, then inspect the binding, proof goal and termination evidence in view `5`.
- Run `./rift start` to prepare dependencies, sign in and solve the bundled example or a supplied MPS file. The launcher supports both source checkouts and extracted archives.
- Reuse stable uv versions in `>=0.11.23,<0.15.0` and offer verified private tools when needed. Fetch up to four wheels concurrently and resume interrupted Mathlib setup.
- Update the English and Chinese guides for *Algorithms on Demand*, including the five benchmark configurations and a WSL 2 setup guide.

## [0.5.0]

- Use one Adaptive agent for solving and Lean proofs. Keep the read-only Observer and native Baseline.
- Add `RIFT.Model`, real-valued semantics, sparse expansion proofs, isolated `rift model bind` and exact rational comparison. Ship examples of global bounds, infeasibility and unboundedness.
- Keep direct solver access for search and optional Lean calls to HiGHS and CP-SAT. Match explicit Lean theorem premises to host-managed session solves without expanding the model again or rerunning the solver. Record the dependencies in `proof.replay`.
- Preserve immediate Baseline termination. Issue versioned Adaptive goals, accept compiled modules via `rift proof finish ./olean` and require independent Lean Replay on the same `baseModel` that passed exact MPS binding for Adaptive termination. Record `lean_replayed` at the verified threshold and keep provisional reports separate.
- Move report and result schemas to version 3. Replace the proof session, workspace mirror, two-signal protocol and custom expansion files with immutable binding snapshots.
- Report `optimal` when the relative gap meets the configured tolerance and preserve the measured gap.
- Add `python-sat` to Adaptive's offline Python environment. Use the `pysat` backend for Boolean SAT solving.

## [0.4.0]

- Upgrade HiGHS and highspy to 1.16.1. Send improving, verified Adaptive solutions to the live HiGHS MIP search by default. Use `--no-inject-solutions` to disable this.
- Replace the single Adaptive session with parallel solve and proof agents sharing one frozen model and a one-way workspace mirror.
- Provide Lean 4 and Mathlib and return exact MPS expansion feedback to Agent 2.
- Finalize on receipt of both `rift solve finish` and `rift proof finish`. Record both timestamps in the result.

## [0.1.0]

- Run a native optimization solver and a Codex session in parallel for LP and MILP models in MPS format.
- Verify candidate solutions with the MIPLIB Checker and report the provenance of bounds and termination decisions.
- Inspect live progress in the terminal or consume JSON and JSON Lines in batch runs.
- Use HiGHS as the default backend, install SCIP on demand, or connect to a locally licensed Gurobi or COPT installation.
- Build release archives for macOS arm64 and Ubuntu x86-64 with pinned dependencies, an example model, and third-party notices.
- Read the experimental protocol and reproduce the cumulative benchmark plot from the aggregate data.
