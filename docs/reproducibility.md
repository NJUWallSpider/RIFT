# Reproducibility

Start with the small shipped model to check an installation. The benchmark below records the paper's designated evaluation runs. The algorithm-design demo is a separate run on one of those inputs.

## Check the installed release

Complete setup and sign in, then run the example from the repository or an extracted release with `rift` on `PATH`. [Setup and sign-in](installation.md#sign-in)

```sh
rift solve examples/first.mps --time-limit 60 --threads 2 --no-tui --format json --output first-result.json
```

Expect `status: "optimal"`, primal and dual bounds of 4, and a relative gap of 0. The tiny model minimizes `X + 2Y` with `X + Y >= 3`, an integer `0 <= X <= 2`, and binary `Y`. Its optimal assignment is `X = 2, Y = 1`. Use `rift verify` to check the emitted solution independently of the running solve. [Verification instructions](result-semantics.md#verify-a-feasible-solution)

## Benchmark protocol

The numbers below predate the v0.2.0 formal acceptance rule. [Two-case upgrade validation](verification.md#validation) reports the new checks separately.

The paper *Mixed-Integer Programming with LLM-Driven Solve-Time Algorithm Design* evaluated all 240 instances in MIPLIB 2017 Benchmark v2. Use the official Benchmark v2 archive and its corresponding test list for the original inputs. The evaluated RIFT source is pinned to commit `bec3e0f78d4806d65cf5ddc6520f05c3815c3bad`. [Paper](https://arxiv.org/abs/2612.10892) · [MIPLIB downloads](https://miplib.zib.de/download.html) · [Evaluated RIFT revision](https://github.com/NJUWallSpider/RIFT/tree/bec3e0f78d4806d65cf5ddc6520f05c3815c3bad)

The Apache-2.0 license also applies to RIFT's original source code and prompts at commit `bec3e0f78d4806d65cf5ddc6520f05c3815c3bad`, the revision used in the paper's computational experiments. Third-party components retain their respective licenses. [License](../LICENSE) · [Third-party notices](../THIRD_PARTY_NOTICES)

| Setting | Designated evaluation |
| --- | --- |
| Inputs | Identical anonymized and row/column-permuted MPS files for all four systems. The transformation preserved the model's mathematical data. |
| Local budget per instance | Eight physical cores on one NUMA node and a 24 GiB memory limit. RIFT allocated four cores to each solving track. |
| Solve budget | 3,600 seconds of wall-clock time and a target relative gap of `1e-4` (0.01%). |
| RIFT | Baseline HiGHS 1.16.0 and Adaptive GPT-6.2-sol via Codex CLI 0.172.0, at high effort. Adaptive could use HiGHS, OR-Tools CP-SAT, or Z3. |
| Comparisons | Gurobi 14.0.0 on 8 cores, HiGHS 1.16.0 on 8 cores, and a fixed portfolio of HiGHS and CP-SAT on 4 cores each. |
| Timing | Model loading, inference, algorithm construction, compilation, execution, and online checking count toward solving time. Setup, login, and post-run review take place outside it. |
| Acceptance | An instance counts if it met the optimality target within the budget or its infeasibility or unboundedness conclusion passed review. RIFT used remote inference in addition to the shared local budget. |

One official record per instance and system supplies the figure. The exported counts align by input hash across all 240 instances. RIFT had 227 reported successful terminations, of which 225 passed post-run review. Those 225 comprise 218 instances that met the optimality target and seven accepted infeasibility conclusions. Thirteen runs reached the time limit, and two reported conclusions failed review.

## Recreate the cumulative plot

The aggregate CSV contains a count at each change in the curve, starting at zero and ending at 3,600 seconds for each system. Group by `system`, order by `elapsed_seconds`, and draw a post-step curve of `instances_solved` against elapsed time. The plot uses a log-scaled time axis beginning at 0.1 seconds. The zero-time record is the initial count. Expected final counts are RIFT 225, Gurobi-8 222, HiGHS-4 + CP-SAT-4 161, and HiGHS-8 156. [Aggregate CSV](assets/benchmark-cumulative.csv) · [Cumulative plot](assets/benchmark-cumulative.svg)

These materials support checking the headline counts and redrawing the comparison. A full experimental replay also needs the designated transformed inputs, per-instance records, and review material.

## Algorithm design on rmatr200-p5

This MIPLIB instance contains 200 binary variables and 37,616 continuous variables. Exactly five binary variables are zero. In the paper run, Adaptive recognized recurrence chains, eliminated the continuous variables from its search, and screened all 2,535,650,040 five-element subsets using a specialized program. The original run closed at **184.60 seconds**. Post-run review independently reconstructed the chain costs and checked the enumeration bound. [Original model](https://miplib.zib.de/instance_details_rmatr200-p5.html)

### Fresh terminal run

The terminal capture below is from a separate **macOS arm64** run with RIFT 0.1.0 and GPT-6.2-sol. The public input was anonymized and permuted with the paper's procedure. The resulting input had the same SHA-256 as the designated evaluation record.

Adaptive independently parsed the recurrence chains, generated and compiled a C++ enumerator, and tested all **2,535,650,040** five-element subsets. It submitted a global lower bound of **4,521**. Baseline had already provided a solution with that objective, and `rift verify` accepted it on the anonymized model. The Controller stopped at **321.156 seconds**. Its final primal trust was `miplib_verified`, and its dual and termination trust were `agent_reported`.

[![Actual RIFT terminal after 321 seconds. Baseline has a MIPLIB-verified objective of 4,521 and Adaptive has submitted a matching agent-reported bound.](assets/rmatr200-p5-tui.png)](assets/rmatr200-p5-tui.png)

The local run used `--backend highs --agent-backends highs,cp-sat,z3 --threads 4 --time-limit 360 --no-observer --network off`. Treat the timing and generated code as one demonstration. Repeat runs can produce different programs, bounds, and runtimes. [Result trust](result-semantics.md)
