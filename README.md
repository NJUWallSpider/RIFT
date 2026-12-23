<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/logos/rift-horizontal-on-dark.svg">
    <img src="brand/logos/rift-horizontal-on-light.svg" width="330" alt="RIFT">
  </picture>
</h1>

**Mixed-Integer Programming with LLM-Driven Solve-Time Algorithm Design**

[Get started](#installation) · [Paper](https://arxiv.org/abs/2612.10892) · [Releases](https://github.com/NJUWallSpider/RIFT/releases) · [Reproducibility](#reproducibility) · [License](#license) · [简体中文](README.zh-CN.md)

## What is RIFT?

RIFT runs a native LP/MILP solver alongside one Adaptive Codex agent. By default, Adaptive searches with authorized tools and proves bounds, infeasibility or unboundedness in Lean. Adaptive must bind its Lean model to the original MPS by exact rational comparison. A resident Lean process independently checks the proof on that same model. A read-only Observer reports progress. [Lean modeling guide](docs/modeling.md)

For a comparison using the v0.1 acceptance rules, run `rift solve examples/first.mps --no-verify`. RIFT skips Lean preparation, binding and proof review. Adaptive can finish with a global bound that closes the gap against a MIPLIB-checked solution, or a consistent infeasibility or unboundedness report. Group runs by the `no_verify` field in `result.json`. Conclusions based on these reports retain `termination.trust = "agent_reported"` and need independent review.

For MIP models, RIFT sends verified improvements from Adaptive to the running HiGHS 1.16.1 solver for pruning. Use `--no-inject-solutions` to [disable injection](docs/configuration.md#highs-solution-injection).

> [!IMPORTANT]
> **Model contents and tool output may enter remote model context.** The default `--network off` restricts Agent tools' public network access and disables web search. Codex still connects to a remote model service. The `baseline-only` backend policy limits which solver Adaptive can use. Adaptive still runs. [Data and tool permissions](docs/configuration.md#tool-permissions-and-remote-inference)

## Demo

[![Actual RIFT terminal after solving first.mps. The primal and dual bounds are both 4, the gap is zero, and the terminal marks the solution MIPLIB verified.](docs/assets/first-tui.png)](docs/assets/first-tui.png)

The screenshot and benchmark describe the original RIFT release. The small example has objective **4**. On a larger instance, Adaptive generated a C++ enumerator during the solve, screened more than 2.5 billion subsets, and supplied the bound that closed the gap. [See the terminal run and the method](docs/reproducibility.md#algorithm-design-on-rmatr200-p5)

## Benchmark Results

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

RIFT targets Apple Silicon on macOS 15 or later and x86-64 on Ubuntu 24.04. With uv 0.13.12 on `PATH`, extract the matching release archive and add its `bin/` directory to `PATH`. The archive includes the example below. The installation guide covers checksum verification, building from source, and getting a CI artifact. [GitHub Releases](https://github.com/NJUWallSpider/RIFT/releases) · [Installation guide](docs/installation.md)

## Quick Start

Put `rift`, Git and elan on `PATH`. Run these commands from an extracted release or source checkout. Setup prepares one shared Python environment with `highspy`, builds the Lean library and checks native model compilation. Rerun `rift setup` after upgrading. Solves reuse the installed packages.

```sh
rift setup
rift login
rift solve examples/first.mps
```

The example has objective **4**. RIFT prints the path to `result.json` when the display closes. To use your own model, pass its `.mps` or `.mps.gz` path. [Command-line and configuration guide](docs/configuration.md)

Use `--threads 4` for four threads per lane or `--baseline-threads 2 --adaptive-threads 6` to set separate budgets. See [CPU and memory limits](docs/configuration.md#cpu-and-memory-limits) for the Linux cgroup requirements and a systemd example.

## How It Works

```mermaid
flowchart TD
  M["MPS model"] --> B["Baseline solver"]
  M --> A["Adaptive · search and proof"]
  A <-->|Search| S["Authorized tools"]
  A <-->|Optional solver calls| L["Lean · HiGHS or CP-SAT"]
  A -->|Model snapshot| E["Exact MPS comparison"]
  E -->|Binding status| C["Controller"]
  B -->|Bounds and solutions| C
  A -->|Reports and compiled modules| C
  C -->|Versioned goal| A
  C <-->|Goal and frozen modules / verdict| K["Lean Replay"]
  C <-->|Check solutions| V["MIPLIB Checker"]
  C --> R["Result, journal and TUI"]
  R --> O["Read-only Observer"]
```

Baseline can stop immediately when its own dual meets the configured gap against either lane’s best verified solution, or when it establishes infeasibility or unboundedness. Adaptive reports progress at any time. By default, the controller issues a proof goal when a report can close the run. Adaptive runs `rift model bind --module BaseModel --decl baseModel` as soon as the original model is ready. Once binding passes, it can submit the proof with `rift proof finish ./olean` and retry after rejection. [Architecture](docs/architecture.md)

## Reproducibility

The repository includes the smoke-test model, the exact software revision used for the benchmark, the experimental protocol, and data for redrawing the cumulative comparison. The case walkthrough identifies what Adaptive generated and what was checked. [Reproducibility guide](docs/reproducibility.md)

## Correctness and Trust

The MIPLIB Checker verifies candidates and recomputes their objectives. `agent_reported` identifies Adaptive mathematical reports. `solver_reported` identifies Baseline conclusions. `lean_replayed` means the kernel checked the theorem for the model bound to the input MPS and RIFT matched any solver premises against host-managed solves in this session. See `proof.replay.solver_dependencies`. Replay does not recompute native checks from `native_decide`, `decide +native` or `bv_decide`. Check `proof`, `termination.trust` and the actual bounds. [Result semantics and verification](docs/result-semantics.md)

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
