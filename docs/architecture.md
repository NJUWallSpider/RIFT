# Architecture

RIFT solves one MPS or MPS.GZ model with two concurrent tracks. A Controller combines the results and decides when to stop.

```mermaid
flowchart TD
  M["MPS model"] --> B["Baseline"]
  M --> A["Adaptive"]
  B -->|Bounds and solutions| C["Controller"]
  A -->|Solutions and claims| C
  C <-->|Verify solutions| V["MIPLIB Checker"]
  C -->|Frozen input and goal| L["Lean verifier"]
  L -->|Verified or rejected| C
  L <-->|Auxiliary infeasibility| S["Solver Broker"]
  C -->|Status and feedback| A
  C --> R["Result and event log"]
  R --> O["TUI and Observer"]
```

## Baseline

Baseline is a separate process for a pinned native solver. HiGHS is the default. Workers load shared libraries at runtime and report incumbents, bounds, and termination details to the Controller. This track runs conventional optimization search independently of Adaptive.

## Adaptive

Adaptive is a Codex session with a writable workspace, a read-only model copy, read access to the Baseline log, and the solver interfaces permitted for the run. It can inspect coefficients, derive a reformulation, write or compile programs, and use their results in a claim. When HiGHS is enabled for Adaptive, it can work on its own copy of the HiGHS source.

RIFT uses Codex Goals to continue the task across turns. Adaptive can inspect the current status and submit candidate solutions or evidence-backed global claims. The Controller can return conflicts and revoke affected claims. [Tool and network settings](configuration.md#tool-permissions-and-remote-inference)

## Controller and Checker

Global claims from Adaptive remain pending while an independent worker builds a Lean challenge over the frozen model. Its proof goal includes the objective direction and exact decimal, where applicable. The worker validates the submission against this challenge and returns a typed receipt to the Controller. Solver assistance requires explicit host configuration. See [proof setup and examples](../proof/README.md).

The Controller sends candidate solutions from both tracks to a separate process derived from the MIPLIB Solution Checker. The Checker compares variable assignments with the original model and recomputes the objective using GMP. Only checked feasible candidates can supply the global incumbent.

The Controller keeps the best active primal and dual information, checks for conflicts, records the source and trust of accepted claims, and applies the gap and termination rules. It coordinates shutdown on time limits, cancellation, or a mathematical conclusion. The result and journal preserve the inputs to that decision. [Result semantics](result-semantics.md)

## Observer and terminal UI

Observer reads solving progress and reports it to the user. The Controller owns the mathematical state and termination decisions. The TUI displays both tracks, the active bounds, the gap, convergence history, and major events. JSON and JSON Lines provide the same result provenance for automation.

## Repository map

| Crate | Responsibility |
| --- | --- |
| `rift` | CLI, dependency setup, Codex sessions, event and result persistence, terminal UI |
| `rift-core` | Controller, claim ledger, bound handling, schemas, and MIPLIB Checker integration |
| `rift-workers` | Native solver adapters and Worker protocol |

Historical settings and the evaluated commit are recorded in the [reproducibility guide](reproducibility.md).
