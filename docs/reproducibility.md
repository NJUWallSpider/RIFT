# Experiments and reproducibility

[Recorded case](#the-markshare2-run) · [Benchmark protocol](#benchmark-protocol) · [Results](#reading-the-results) · [Source revisions](#source-revisions)

**Mixed-Integer Programming with Verifiable LLM-Driven Solve-Time Algorithm Design** evaluated the [v0.5.0 code](https://github.com/NJUWallSpider/RIFT/tree/24630be80f143fec7a69acee6a7fd1c2b2050bac). Version 0.6.0 adds the guided replay and one-command setup. The checked-in data lets you follow one run and redraw the aggregate figure. The repository omits the benchmark models, complete run directories and agent transcripts.

## Reproduce the paper

The [paper-v2 release](https://github.com/NJUWallSpider/RIFT/releases/tag/paper-v2) provides two archives of the v0.5.0 experiments. Both include measurements, scripts and case evidence. The [full archive](https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2/RIFT-experiments-full.zip) (11.5 MB) also includes agent conversations and programs. The [compact archive](https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2/RIFT-experiments-core.zip) (2.0 MB) suffices to reproduce the tables and figures. The [software release](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.6.1) provides the current CLI.

### Read the agent conversations

Run these commands in an empty directory with Python 3.11 or later. They verify the full archive and its 24 bundles, then export one session as JSON Lines.

```bash
base=https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2
curl -fLO "$base/RIFT-experiments-full.zip" &&
  curl -fLO "$base/RIFT-experiments-full.zip.sha256" &&
  shasum -a 256 -c RIFT-experiments-full.zip.sha256 &&
  unzip -q RIFT-experiments-full.zip &&
  cd RIFT-experiments &&
  python3 agents/read.py --check &&
  python3 agents/read.py rift markshare2 > markshare2.jsonl
```

Use `agents/index.csv` to find other runs. Across six configurations, the archive contains 704 nonempty conversations and 8,289 source files. Of 714 indexed sessions, seven lacked logs and three had empty logs. Six additional runs have metrics only. The archive README explains how the exporter handles incomplete events, large outputs and machine-specific paths.

### Recompute the metrics

If you downloaded the full archive above, run `python3 reproduce.py --metrics-only` in `RIFT-experiments`. To use the compact archive instead, follow the steps below. Both ZIP files extract to the same directory name.

With Python 3.11 or later, run the following in an empty directory. Only the downloads need a connection.

```bash
base=https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2
curl -fLO "$base/RIFT-experiments-core.zip" &&
  curl -fLO "$base/SHA256SUMS" &&
  shasum -a 256 -c SHA256SUMS &&
  unzip -q RIFT-experiments-core.zip &&
  cd RIFT-experiments &&
  python3 reproduce.py --metrics-only
```

On Linux, `sha256sum -c SHA256SUMS` also works. Check `out/metrics.csv` against the table below and `out/sources.csv` for the proof breakdown. For the four experimental figures, run `uv run --python 3.14.6 --with-requirements requirements.txt python reproduce.py` in the extracted folder.

To regenerate the anonymized inputs separately, run `python3 scripts/prepare_inputs.py` in that folder. The script checks the official MIPLIB archive and all 240 input hashes. Use `--archive /path/to/benchmark.zip` to work offline, or `--sample60` for the ablations. Both archives omit benchmark models and compiled environments.

## Check an installation

Run `rift demo` to follow a recorded case offline. To test a live solve, run `rift start --no-tui`. This prepares the environment and uses remote inference after sign-in. [Installation guide](installation.md#first-solve)

The bundled [first.mps](../examples/first.mps) minimizes `X + 2Y` under `X + Y ≥ 3`, with integer `0 ≤ X ≤ 2` and binary `Y`. Its only feasible assignment is `X = 2, Y = 1`. Expect status `optimal`, primal and dual bounds of 4, and zero gap. [Check the saved solution](result-semantics.md#verify-a-feasible-solution)

## The markshare2 run

**Why keep solving after finding a solution of value 1?** The objective is a sum of nonnegative integer-valued slacks. A solution with value 0 could still exist. The agent has to rule it out or obtain a sufficient lower bound another way.

Run `rift demo` and use → to advance one chapter at a time. Press **5** to inspect the proof goal. The clock shows original session time. The two method notes explain the algorithm while the proof is being built. They give no discovery timestamps.

| Session time | Event | What the Controller can use |
| ---: | --- | --- |
| 0.387 s | HiGHS improves the incumbent from 10,512 to 74. | Its lower bound is 0. |
| 5.731 s | HiGHS reaches 22. | The relative gap remains 100%. |
| 41.661 s | The first Lean model fails to compile. | Search continues. |
| 52.172 s | Revision 2 matches all 74 columns and 7 rows. | A proof can refer to this model. |
| 88.580 s | The Checker accepts the agent's solution of value 1. | The primal bound is 1. |
| 93.040 s | Adaptive reports a lower bound of 1. | The active goal requires at least 0.9999. The usable dual bound is still 0. |
| 331.163 s | Adaptive submits its proof. | Independent checking begins. |
| 331.429 s | The proof passes. | The Controller accepts 0.9999, meeting the 0.01% target. |
| 331.920 s | The session finishes. | End-to-end time including overhead outside the session is **332.21 s**. |

**How the proof works.** After eliminating fixed variables, the seven rows have the form `Ax + s = d`. The 60 components of `x` are binary. A zero objective requires `Ax = d`. The agent forms an integer linear combination of the rows, so every such assignment must also satisfy `Σ wᵢxᵢ ≡ B (mod 2⁶²)`.

The agent splits the 60 variables into groups of 12, 18, 12 and 18. Let `u` and `v` denote the sums over the first and second pair of groups. For each of the 8,192 possible low-bit values `r`, it compares `u ≡ r` and `v ≡ B − r` modulo `2¹³`, looking for `u ≡ B − v` modulo `2⁶²`. Native evaluation finds no match. The Lean proof establishes that this search covers every binary assignment. Thus at least one nonnegative slack must be at least 1.

The checked goal uses the threshold `1 − 0.0001 × |1| = 0.9999`. The proof audit records five native computation axioms and zero managed solver premises. The recorded independent check took 0.265 s. See [completion and trust](result-semantics.md#completion-and-trust) for what those dependencies mean. The guided playback reads selected events without rerunning the proof or search.

## Benchmark protocol

- **Inputs.** All 240 instances of [MIPLIB 2017 Benchmark v2](https://miplib.zib.de/download.html). Seed 42 assigns instance identifiers. Each original filename and the seed initialize a separate generator to anonymize names and reorder rows and columns. Integer markers and references in `RHS`, `RANGES` and `BOUNDS` follow the permutations. Numerical fields, objective offsets and sense are preserved. All five configurations receive identical files.
- **Budget.** Each run has 3,600 s to reach a 0.01% relative gap or establish infeasibility or unboundedness. The RIFT clock includes remote inference, algorithm design, execution, proof construction and independent checking.
- **Host.** Ubuntu 24.04.5 LTS, AMD EPYC 9755, 128 physical cores, 192 GiB RAM. RIFT used two local cores for HiGHS 1.16.1 and six for Adaptive, with `gpt-6.3-astra` at high reasoning effort. There was no per-instance memory cap. [Resource configuration](configuration.md)
- **Comparisons.** Gurobi 14.0.0 and HiGHS 1.16.1 ran with the physical core counts in their labels. The simulated portfolio takes the earlier valid finish from separate four-core runs. OR-Tools CP-SAT 9.15.6755 could represent 74 inputs. The other 166 use HiGHS-4 alone because they contain continuous variables (151), unbounded integer domains (11) or out-of-range scaled objective terms or values (4).

## Reading the results

| Method | Solved | Feasible | Rejected | SGM-1 (s) | PAR-2 (s) | PDI (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **RIFT** | **236** | **233** | 0 | 144.23 | **435.20** | **118.94** |
| Gurobi-8 | 231 | 231 | 0 | **43.12** | 488.62 | 146.91 |
| HiGHS-8 | 169 | 224 | 1 | 296.82 | 2,458.31 | 583.06 |
| HiGHS-4 | 162 | 225 | 0 | 344.37 | 2,657.73 | 606.05 |
| HiGHS-4 ∥ CP-SAT-4 (simulated) | 172 | 227 | 0 | 232.12 | 2,331.76 | 491.77 |

**Solved** counts accepted finishes. **Feasible** counts inputs with a feasible solution, including runs that timed out with an incumbent. The one rejected report is HiGHS-8 on `app1-2`, which returned −37 despite a feasible value of −41.

**SGM-1** is the geometric mean of times shifted by one second, minus one. Unsolved cases receive 3,600 s. **PAR-2** is the arithmetic mean with 7,200 s for each unsolved case. **PDI** integrates the normalized primal–dual gap over the hour. Missing bounds incur unit gap. RIFT counts an Adaptive global bound only after the Controller accepts it. Conventional solver estimates use logs and callbacks.

Gurobi-8 was faster on 190 of the 228 jointly solved instances. RIFT solved eight that Gurobi-8 missed, all with accepted Adaptive proofs. Gurobi-8 solved three that RIFT missed. RIFT's 236 finishes comprise 229 gap closures and seven infeasibility conclusions. The decisive global claim came from Baseline on 125 instances and a checked Adaptive proof on 111, regardless of which lane found the best feasible solution.

## Recreate the cumulative plot

From the project root, run `python3 docs/plot-benchmark.py`. It uses the Python standard library and writes [benchmark-cumulative.svg](assets/benchmark-cumulative.svg) from [benchmark-cumulative.csv](assets/benchmark-cumulative.csv). Each row gives all five cumulative counts at the indicated time. The graph uses a logarithmic time axis and holds each count until the next update. At 60 s, Gurobi-8 led 138 to 64. At 1,800 s, RIFT led 233 to 224.

## Source revisions

For each variant, check out the linked revision and use the listed configuration. Each link identifies the complete source tree for that run. The two 240-instance configurations use the full benchmark. The other four comparisons use the same 60-instance stratified sample.

| Configuration | Revision | Setting |
| --- | --- | --- |
| RIFT | [v0.5.0](https://github.com/NJUWallSpider/RIFT/tree/v0.5.0) | Main configuration, proof checks enabled |
| RIFT w/o Mandatory Proofs | [v0.5.0](https://github.com/NJUWallSpider/RIFT/tree/v0.5.0) | `--no-verify` keeps candidate checks and permits reported global claims |
| No Solution Injection | [v0.5.0](https://github.com/NJUWallSpider/RIFT/tree/v0.5.0) | `--no-inject-solutions` prevents feedback to HiGHS |
| Adaptive-only | [c392a4d7](https://github.com/NJUWallSpider/RIFT/commit/c392a4d7e67412e66c62d45da76a4b7ba454d0e2) | Run only Adaptive |
| Solver Orchestration | [c61e666f](https://github.com/NJUWallSpider/RIFT/commit/c61e666fe59d2f74d8df7b6208da0ffcee9a0ea3) | Schedule and configure solvers on the original model |
| Fixed Matrix Base | [67045bc3](https://github.com/NJUWallSpider/RIFT/commit/67045bc30a2af92d54d610dac946ad20c80dae9b) | Prove the claim on a fixed sparse translation. Keep executable modeling for auxiliary solver calls. |

The 60-instance sample uses four strata based on HiGHS-8 difficulty and draws 15 instances from each with seed `20261223`. Remote inference and parallel search can vary between runs. The replay preserves the decisions and times of the recorded case.
