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
  A <-->|CP-SAT and HiGHS requests| S["Solver Broker"]
  S -->|Session facts| L
  C -->|Status and feedback| A
  C --> R["Result and event log"]
  R --> O["TUI and Observer"]
```

## Baseline

Baseline is a separate process for a pinned native solver. HiGHS is the default. Workers load shared libraries at runtime and report incumbents, bounds, and termination details to the Controller. This track runs conventional optimization search independently of Adaptive.

## Adaptive

Adaptive is a Codex session with a writable workspace, a read-only model copy, read access to the Baseline log, and the solver interfaces permitted for the run. It can inspect coefficients, derive a reformulation, write or compile programs, and use their results in a claim. Adaptive uses approved solvers as black boxes through their command-line tools and public APIs.

RIFT uses Codex Goals to continue the task across turns. Adaptive can inspect the current status and submit candidate solutions or global claims without evidence files. The Controller can return conflicts and revoke affected claims. [Tool and network settings](configuration.md#tool-permissions-and-remote-inference)

## Session Solver Broker

Adaptive’s Python environment routes supported OR-Tools feasibility calls and synchronous highspy LP/MIP calls over the existing report channel. The host enforces the backend allowlist and runs pinned bindings in a separate interpreter without client hooks. Identical running requests share a worker. Completed searches can return their full response, while a change to the search parameters starts a fresh task. Unsupported calls fall back locally without trusted facts.

The broker stores frozen requests and responses under `broker/tasks` and mathematical facts under `broker/facts` in the private run directory. The fact hash covers the solver version, numerical or integer model, conclusion and bound. Search settings and names do not affect this hash. After the imports in `Solution.lean`, each `rift_fact "<id>"` adds a Lean premise in source order. Draft checks and formal submissions resolve the same references. Online replay matches them to host records or solves again. Standalone replay checks the embedded snapshots with fresh searches. Lean checks the implication to the original goal. Only the Controller can accept a global claim.

## Controller and Checker

The host publishes the read-only Lean module `Instance` before Adaptive starts. A candidate declaration goes into the ledger with `agent_reported` trust. Only a checked incumbent together with a compatible Adaptive bound meeting the gap limit can trigger a numeric goal. For incumbent p and gap tolerance ε, the required lower bound is p − ε|p| for minimization. The required upper bound is p + ε|p| for maximization. The Controller compares decimal quantities before rounding for display. Infeasibility can trigger a goal without a feasible witness.

At most one goal is active. The Controller freezes its threshold, publishes `Goal.lean` and notifies Adaptive. A report can be superseded or refuted without changing that threshold. When a new witness contradicts the threshold, outstanding attempts become invalid. The baseline can finish independently.

Online `rift proof verify` freezes the sources and referenced models in one submission. The Controller resolves the supplied goal ID at admission. The host constructs premises from the frozen definitions, checks them independently and replays the theorem against a separate export. The host caches immutable modules, challenge exports, successful Native checks and broker facts within this solve. Only a successful replay can promote an Adaptive conclusion. See [proof setup and examples](../proof/README.md).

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
