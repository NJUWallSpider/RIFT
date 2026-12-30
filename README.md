<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/logos/rift-horizontal-on-dark.svg">
    <img src="brand/logos/rift-horizontal-on-light.svg" width="238" alt="RIFT">
  </picture>
</h1>

**[Mixed-Integer Programming with Verifiable LLM-Driven Solve-Time Algorithm Design](https://arxiv.org/abs/2612.10892)**

Haozhen Bai, Qian Hu, Caihua Chen · [PDF](https://arxiv.org/pdf/2612.10892) · [BibTeX](#citation)

[Download v0.7.1](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.7.1) · [Reproduce the paper](https://github.com/NJUWallSpider/RIFT/releases/tag/paper-v2) · [Install and uninstall](docs/installation.md) · [Watch a solve](#watch-a-solve) · [Run your own model](#run-your-own-model) · [Windows / WSL 2](docs/windows.md) · [Results](#benchmark-results) · [简体中文](README.zh-CN.md)

RIFT pairs a conventional mixed-integer programming solver with an LLM agent. The agent designs algorithms for the current instance. RIFT decides which global claims would justify stopping and independently checks a Lean proof before relying on an agent's claim.

**The paper evaluated v0.5.0.** RIFT solved **236 of 240** MIPLIB 2017 Benchmark v2 instances. Agent proofs were decisive in **111** cases. Each run had one hour and a target relative gap of **0.01%**. [Benchmark details](#benchmark-results)

Run `source ./install.sh` once from the extracted archive in Bash or Zsh, then choose a path.

| Goal | Command | What to expect |
| --- | --- | --- |
| Follow a real case | `rift demo` | Offline replay. No login, solver downloads or inference quota |
| Review downloads and settings | `rift start --plan` | Read-only local checks. Add a model path after `start`. No downloads, login or run directory |
| Solve the example or your model | `rift start` | Confirm downloads and sign in. Remote inference may consume quota. The example objective is **4** |

For a first verified solve, allow about 2–2.3 GB for the Lean project and 3.3 GB for its toolchain, plus Python, solvers and temporary downloads. Run `rift storage` to inspect existing local data.

## Watch a solve

On `markshare2`, the agent finds a solution worth **1**. Could the optimum be **0**? Watch the lower bound stay at 0 while the agent builds a proof.

[![Recorded markshare2 dashboard. The agent reports 1. The dual bound changes from 0 to 0.9999 only after independent proof acceptance.](docs/assets/markshare2.gif)](docs/reproducibility.md#the-markshare2-run)

In Bash or Zsh, run the installer once from the extracted **0.7.1** archive or a [source checkout with build tools](docs/installation.md#build-from-source).

```bash
source ./install.sh
rift demo
```

Run `rift` from any directory, including in new terminals. The replay needs no account, runtime setup or inference quota. To update, run the installer from the new version. [Uninstall](docs/installation.md#uninstall) with `rift uninstall`.

**Space** pauses or resumes. **← / →** step through the case. **+ / −** adjust speed. Press **5** for the proof, **1** for the dashboard, **?** for help or **Q** to leave. Use `rift demo --no-tui` for a text walkthrough.

## Run your own model

[macOS on Apple Silicon and Ubuntu x86-64](docs/installation.md) · [Windows x64 with WSL 2](docs/windows.md)

> [!IMPORTANT]
> Live solves use remote Codex inference and may consume account quota. Model contents and tool output may enter the remote context, including with `--network off`. Use data you are authorized to share. [Tool permissions](docs/configuration.md#tool-permissions-and-remote-inference)

```bash
rift start
```

The first run prepares HiGHS, Python and Lean, checks your sign-in and solves [first.mps](examples/first.mps). Expect an objective of **4**. Review the downloads and sign in when prompted. [Setup](docs/installation.md#set-up-runtime-dependencies) reuses any stable `uv` in `>=0.11.23,<0.15.0` and offers a private copy otherwise.

To keep the bundled input for a complete walkthrough, use `rift start --keep-input` on that first run. When it finishes, press **Q** if the dashboard is open. In a new terminal, run `rift runs list`. Copy the ID into `rift runs show ID`. Look for the MIPLIB-checked objective **4** and copy the `rift verify … --run …` command shown at the end. This checks feasibility and the objective again. The global conclusion has its own evidence. [Read saved results](docs/installation.md#recover-a-run)

Review a 300-second run before using your own model. Setup and login are outside the budget. Freezing and reading the model count toward it.

```bash
rift start "My model.mps.gz" --time-limit 300 --plan
rift start "My model.mps.gz" --time-limit 300
```

Once set up, run `rift solve` in your model directory. Replace `model.mps` with your filename. A saved run leaves a summary, file paths and a copyable `rift runs show ID` command in the terminal. Press **Q** to leave a finished screen. During a solve, **Q** asks for confirmation. Press **Enter** to stop or **Esc** to continue. **Ctrl+C** requests an immediate stop. Checked solutions are kept.

```bash
rift solve model.mps --time-limit 300 --relative-gap 0.0001
rift solve model.mps --format json --output result.json
```

Prefer to review each step separately? Run `rift setup`, `rift login` and `rift solve model.mps`. Use `rift doctor` for a local report or `rift doctor --strict --format json` in scripts. [Readiness checks](docs/installation.md#local-preflight)

By default RIFT releases the input snapshot after the run. Use `rift solve model.mps --keep-input` to archive a copy with the result. [Run storage](docs/configuration.md#run-storage)

Use `--language en` or `--language zh` for prompts and the result summary. An explicit flag overrides `ui.language` in the configuration. `--output` writes an extra copy in an existing directory. If that fails during a solve, stderr gives the saved `result.json` path. [Recovery and exit codes](docs/result-semantics.md#read-a-result)

For batch processing, use the [Python example and timeout cases](docs/result-semantics.md#batch-analysis). A time limit can return 0 with a useful feasible solution.

## What permits a stop?

| Evidence | What the Controller can use |
| --- | --- |
| Checked candidate | The MIPLIB Checker tests the assignment against the input with numerical tolerances and recomputes its objective. An improvement can help the live HiGHS search. |
| Baseline conclusion | The conventional solver can finish independently under its own trust assumptions. |
| Adaptive claim | With proof checks enabled by default, the claim stays provisional until the proof passes for the model bound to the original MPS. |

In the replay, the verified candidate has value 1. The agent rules out 0 with a custom search over four groups of binary variables. The Controller needs a lower bound of **0.9999** for its gap target. That is the bound recorded when the proof passes. [Follow the mathematics and timestamps](docs/reproducibility.md#the-markshare2-run).

RIFT checks compiled proof terms and audits their dependencies. Native computation and managed solver results carry explicit trust assumptions. Inspect `termination.trust`, `dual_trust` and `proof.replay` in the result. [Result semantics](docs/result-semantics.md) · [Architecture](docs/architecture.md) · [Lean modeling](docs/modeling.md)

## Benchmark results

**These measurements are from v0.5.0.** Agent proofs were decisive in 8 of the 9 cases Gurobi-8 left unsolved. The one-hour budget included remote inference, algorithm design, execution and proof checking. See [reproduction instructions](docs/reproducibility.md).

All five configurations used the same anonymized, row- and column-permuted instances. RIFT used two local cores for HiGHS and six for Adaptive, plus remote inference. The suffixes give physical core counts.

| Method | Solved | Feasible | SGM-1 (s) | PAR-2 (s) |
| --- | ---: | ---: | ---: | ---: |
| **RIFT** | **236** | **233** | 144.23 | **435.20** |
| Gurobi-8 | 231 | 231 | **43.12** | 488.62 |
| HiGHS-8 | 169 | 224 | 296.82 | 2,458.31 |
| HiGHS-4 | 162 | 225 | 344.37 | 2,657.73 |
| HiGHS-4 ∥ CP-SAT-4 (simulated) | 172 | 227 | 232.12 | 2,331.76 |

Gurobi-8 was faster on 190 of the 228 jointly solved instances. At one hour, RIFT had closed 229 gaps and proved infeasibility on 7 instances. Baseline supported 125 stops and independently checked Adaptive proofs supported 111.

![Cumulative solved instances. At one minute Gurobi-8 leads 138 to 64. At 30 minutes RIFT leads 233 to 224.](docs/assets/benchmark-cumulative.svg)

Download the [full archive with agent conversations and code](https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2/RIFT-experiments-full.zip) (11.5 MB) or the [compact archive](https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2/RIFT-experiments-core.zip) (2.0 MB). Both include the paper’s v0.5.0 results. [Checksums](https://github.com/NJUWallSpider/RIFT/releases/tag/paper-v2) · [Read a conversation or regenerate the inputs](docs/reproducibility.md#reproduce-the-paper)

After extraction, run `python3 reproduce.py --metrics-only` in `RIFT-experiments` with Python 3.11 or later. This check runs offline. The current software release is v0.7.1.

[Experimental protocol and case study](docs/reproducibility.md) · [Aggregate curve data](docs/assets/benchmark-cumulative.csv) · [Experiment revision v0.5.0](https://github.com/NJUWallSpider/RIFT/tree/v0.5.0)

## Citation

```bibtex
@misc{bai2026rift,
  title         = {{Mixed-Integer Programming with Verifiable LLM-Driven Solve-Time Algorithm Design}},
  author        = {Haozhen Bai and Qian Hu and Caihua Chen},
  year          = {2026},
  eprint        = {2612.10892},
  archivePrefix = {arXiv},
  primaryClass  = {math.OC},
  doi           = {10.48550/arXiv.2612.10892},
  url           = {https://arxiv.org/abs/2612.10892}
}
```

## Project

[Installation](docs/installation.md) · [Configuration and keys](docs/configuration.md) · [Software citation](CITATION.cff) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

RIFT's source code and prompts are licensed under Apache 2.0. Third-party components carry their own terms. [License](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES)
