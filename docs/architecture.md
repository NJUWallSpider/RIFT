# Architecture

RIFT solves one MPS or MPS.GZ model with two concurrent tracks. A Controller combines the results and decides when to stop.

```mermaid
flowchart TD
  M["MPS model"] --> B["Baseline"]
  M --> A["Adaptive · one Codex session"]
  M --> E["GMP reader and exact comparator"]
  A -->|Model snapshot| E
  E -->|Binding status| C["Controller"]
  A -->|Reports and proof finish| C
  A <-->|Explore directly| S["Authorized solver interfaces"]
  A <-->|Lean proof premises| L["HiGHS or CP-SAT via Lean"]
  B -->|Bounds and solutions| C
  C -->|Verified improvements for HiGHS MIP| B
  C <-->|Check candidates| V["MIPLIB Checker"]
  C -->|Status and feedback| A
  C --> R["Result and event log"]
  R --> O["TUI and read-only Observer"]
```

## Baseline

Baseline is a separate process for a pinned native solver. HiGHS is the default. Workers load shared libraries at runtime and report incumbents, bounds, and termination details to the Controller. When [solution injection](configuration.md#highs-solution-injection) is enabled, the Controller sends the content hash of a better, checked Adaptive solution over the HiGHS worker's private stdin. A reader thread loads the immutable SOL file in original column order. At the next MIP user solution callback, the worker supplies the values through `Highs_setCallbackSolution`. HiGHS checks feasibility and updates its incumbent without restarting the tree.

The worker records submissions in `baseline/stdout.log`. A HiGHS progress row marked `X` indicates a user solution. The Controller keeps the original Adaptive claim and only updates Baseline's reported primal bound from independently verified worker reports.

## Adaptive

Adaptive runs one Codex session in `adaptive/workspace/`. It uses Codex Goals to continue across turns. The session reads the frozen MPS, solver log and current Controller status. Its environment includes Lean, Mathlib, the RIFT library and a pinned read-only Python environment. The [backend policy](configuration.md#tool-permissions-and-remote-inference) determines which solver interfaces Adaptive may use.

Adaptive can explore and search directly with the allowed tools, while binding and proof work proceed independently. If a proof takes a HiGHS or CP-SAT conclusion as a premise, Adaptive runs the corresponding model through the Lean adapter and records the returned conclusion as a hypothesis. An independent proof needs no solver replay.

A single `Model V` can be submitted for exact comparison, passed to the fixed HiGHS or CP-SAT adapter and used in a Lean theorem. The mathematical interpretation lives in `Problem` and `Semantics`. The model's index space maps typed variable keys to finite column ordinals. Library proofs cover validation, flattening, linear expansion, original column values, feasibility and objective preservation. An explicit solver hypothesis can supply a bound for a relaxation if the proof transfers it to the original problem. See [modeling in Lean](modeling.md) for executable examples.

## Model binding

`rift model bind --module BaseModel --decl baseModel` streams a source snapshot to the Controller. The host stores the immutable bytes under a content hash, assigns a revision and queues an asynchronous comparison. The host rebuilds the module and its dependencies in a new directory, using read-only trusted imports before any submission. The fixed exporter checks the model declaration and its dependency closure. It runs without executing submitted module initializers at export time.

The host compares the resulting exact rational records with the GMP reader's original projection. Row and column order may differ. Names, domains, direction, objective offset, right-hand sides and all nonzero terms must agree. A successful receipt includes the column permutation. `rift status --json` and the journal expose progress and differences. A subsequent submission supersedes the previous revision. A stopped run marks its unfinished binding as interrupted.

The binding trust boundary includes the reader, compiler, isolated execution, exporter and comparator. The binding check concerns model data. The host accepts Adaptive's mathematical reports without independently replaying the final theorem or certifying solver output.

## Controller and Checker

The Controller sends candidate solutions from both tracks to a separate process derived from the MIPLIB Solution Checker. The Checker compares variable assignments with the original model and recomputes the objective using GMP. Only checked feasible candidates can supply the global incumbent.

The Controller tracks bounds and claims, revokes contradictory Adaptive reports and sends feedback to the active turn. Baseline can end the run using its own dual bound with the best verified solution from either lane. It can also report infeasibility or unboundedness. Adaptive sends `rift proof finish` after reporting its conclusion. The signal starts finalization immediately, including when binding or candidate checks are pending. The Controller preserves accepted numbers and their provenance. [Result semantics](result-semantics.md)

## Observer and terminal UI

Observer uses its own read-only Codex session. It can inspect the Baseline log, Adaptive transcript and workspace, binding receipts and Controller events. It can report model or proof progress even with unchanged bounds. The TUI shows both lanes and the latest binding with or without Observer. `binding_updated` and `proof_finished` are distinct events. Observer has no vote in any termination or trust decision. JSON and JSON Lines carry the same final provenance.

## Repository map

| Component | Responsibility |
| --- | --- |
| `rift` | CLI, dependency setup, Codex sessions, event and result persistence, terminal UI |
| `rift-core` | Controller, claim ledger, bound handling, schemas, and MIPLIB Checker integration |
| `rift-workers` | Native solver adapters and Worker protocol |
| `lean/` | Modeling, semantics, projections, isolated binding and explicit solver adapters |

Historical settings and the evaluated commit are recorded in the [reproducibility guide](reproducibility.md).
