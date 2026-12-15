<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/logos/rift-horizontal-on-dark.svg">
    <img src="brand/logos/rift-horizontal-on-light.svg" width="330" alt="RIFT">
  </picture>
</h1>

**Mixed-Integer Programming with LLM-Driven Solve-Time Algorithm Design**

[Get started](#installation) · [Paper](https://arxiv.org/abs/2612.10892) · [Releases](https://github.com/NJUWallSpider/RIFT/releases) · [Reproducibility](#reproducibility) · [License](#license) · [简体中文](README.zh-CN.md)

## What is RIFT?

RIFT solves linear and mixed-integer programs in MPS format by running a native solver alongside two independent Codex agents. Adaptive develops solution methods. Proof studies the same model and can submit a formal bound or infeasibility proof through VERIFT. The native solver can finish independently.

> [!IMPORTANT]
> **Model contents and tool output may enter remote model context.** The default `--network off` restricts Agent tools' public network access and disables web search. Codex still connects to a remote model service. Both agents can read the model. Proof can also read Adaptive’s workspace and filtered activity. Observer has read-only access to both workspaces, visible research activity and public draft receipts. Use `--no-observer` to disable its reports. The `baseline-only` policy limits solver tools while the agents still run. [Data and tool permissions](docs/configuration.md#tool-permissions-and-remote-inference)

## Demo

[![Actual RIFT terminal after solving first.mps. The primal and dual bounds are both 4, the gap is zero, and the terminal marks the solution MIPLIB verified.](docs/assets/first-tui.png)](docs/assets/first-tui.png)

On the small example, HiGHS supplies the incumbent and the Controller verifies it before stopping at objective **4**. In a historical v0.1.0 run on a larger instance, Adaptive generated a C++ enumerator during the solve, screened more than 2.5 billion subsets, and supplied the bound that closed the gap. [See the terminal run and the method](docs/reproducibility.md#algorithm-design-on-rmatr200-p5)

## Benchmark Results

These are the paper’s historical results. The v0.2.0 decision rule is stricter. [Upgrade checks](docs/verification.md#validation)

MIPLIB 2017 Benchmark v2 · 240 instances · 3,600 s per instance · 0.01% target relative gap

| System | Instances solved |
| --- | ---: |
| **RIFT** | **225** |
| Gurobi 14.0, 8 cores | 222 |
| HiGHS + CP-SAT, 4 + 4 cores | 161 |
| HiGHS 1.16.0, 8 cores | 156 |

[![Cumulative instances solved from 0.1 seconds to one hour. Gurobi leads early. At one hour RIFT reaches 225, Gurobi 222, the fixed portfolio 161, and HiGHS 156.](docs/assets/benchmark-cumulative.svg)](docs/assets/benchmark-cumulative.svg)

All systems used the same anonymized and permuted inputs and the same local limits of 8 cores and 24 GiB per instance. RIFT also used remote model inference. Post-run review accepted 225 of RIFT's 227 reported successful terminations. [Protocol and aggregate data](docs/reproducibility.md#benchmark-protocol)

## Installation

RIFT targets Apple Silicon on macOS 15 or later and x86-64 on Ubuntu 24.04. With uv 0.13.12 on `PATH`, extract the matching release archive and add its `bin/` directory to `PATH`. Full Proof setup also uses Rustup, elan, Git and the platform sandbox. Run `rift doctor` to see which components are available. The installation guide covers checksum verification, building from source, and getting a CI artifact. [GitHub Releases](https://github.com/NJUWallSpider/RIFT/releases) · [Installation guide](docs/installation.md)

## Quick Start

With `rift` on `PATH`, open an extracted release or a source checkout and run these commands.

```sh
rift setup
rift doctor
rift login
rift solve examples/first.mps
```

Look for `OPTIMAL`, objective **4**, and a 0% gap. Press `q` to close the finished view. RIFT prints the path to `result.json`. To use your own model, pass its `.mps` or `.mps.gz` path. [Command-line and configuration guide](docs/configuration.md)

## How It Works

```mermaid
flowchart TD
  M["MPS model"] --> B["Baseline solver"]
  M --> A["Adaptive · Codex"]
  M --> P["Proof · Codex"]
  A -->|Read-only work| P
  C -->|Frozen request| P
  P -->|Case and Lean proof| H["Host VERIFT"]
  H -->|Receipt| C
  B --> C["Controller"]
  A --> C
  C <-->|Check solutions| V["MIPLIB Checker"]
  C --> R["Result, journal, and TUI"]
```

Baseline runs conventional search. Adaptive can inspect the model and Baseline progress, develop a specialized method, and submit solutions or global claims. The Controller checks candidate solutions, aggregates active bounds, and applies the termination rules. Observer reports solver and proof progress, including checks that continue after Adaptive finishes. [Architecture](docs/architecture.md)

## Reproducibility

The repository includes the smoke-test model, the exact software revision used for the benchmark, the experimental protocol, and data for redrawing the cumulative comparison. The case walkthrough identifies what Adaptive generated and what was checked. [Reproducibility guide](docs/reproducibility.md)

## Correctness and Trust

RIFT uses the MIPLIB Checker to verify candidate feasibility and recompute the objective. A sufficiently strong native bound can close the gap. Other global claims require an independently checked VERIFT receipt. A displayed candidate gap of zero can still be awaiting verification. Use `rift replay RUN/review --model ORIGINAL.mps` to recheck the decision. Inspect `termination.trust`, `dual_trust`, and the supporting claims before relying on a global conclusion. For critical decisions, independently validate the bound or proof under your own acceptance criteria. [Result semantics and verification](docs/result-semantics.md)

## Citation

If you reference RIFT's methods or benchmark results, cite the paper by Haozhen Bai, Qian Hu, and Caihua Chen (2026). [arXiv:2612.10892](https://arxiv.org/abs/2612.10892)

```bibtex
@misc{bai2026mixedintegerprogrammingllmdrivensolvetime,
  title         = {Mixed-Integer Programming with {LLM}-Driven Solve-Time Algorithm Design},
  author        = {Haozhen Bai and Qian Hu and Caihua Chen},
  year          = {2026},
  eprint        = {2612.10892},
  archivePrefix = {arXiv},
  primaryClass  = {math.OC},
  url           = {https://arxiv.org/abs/2612.10892}
}
```

## License

RIFT's source code and prompts are licensed under Apache 2.0. Third-party components carry their own license terms. [License](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES)

[Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Security](SECURITY.md)
