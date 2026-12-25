# Architecture

RIFT solves one MPS or MPS.GZ model with two concurrent tracks. A Controller combines the results and decides when to stop.

```mermaid
flowchart TD
  M["MPS model"] --> B["Baseline"]
  M --> A["Adaptive · one Codex session"]
  M --> E["GMP reader and exact comparator"]
  A -->|Model snapshot| E
  E -->|Binding status| C["Controller"]
  A -->|Reports and compiled modules| C
  C -->|Versioned goal| A
  C <-->|Goal and frozen modules / verdict| K["Lean Replay"]
  A <-->|Explore directly| S["Authorized solver interfaces"]
  A <-->|Optional solver calls| L["HiGHS or CP-SAT via Lean"]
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

Before starting the solve clock, RIFT resolves the shared read-only Python environment built by `rift setup`. All backend policies use the same environment, including `highspy`. The Agent and the host solver service use the same resolved interpreter for the session. When setup rebuilds the environment it publishes the replacement atomically. Existing sessions keep their original paths.

RIFT freezes and inspects the MPS while staging the sandbox and Lean files independently. Baseline starts as soon as the controller has the input metadata. The first Adaptive goal can start while Replay and binding are still warming up.

Adaptive runs one Codex session in `adaptive/workspace/`. It uses Codex Goals to continue across turns. The session reads the frozen MPS, solver log and current Controller status. By default its environment includes Lean, Mathlib, the RIFT library and a pinned read-only Python environment. The [backend policy](configuration.md#tool-permissions-and-remote-inference) determines which solver interfaces Adaptive may use.

Adaptive can explore directly with the allowed tools. For proof premises, `HiGHS.solve` and `CPSAT.solve` send the model application, frozen custom modules and options over the session report channel. The host controls the process, pinned adapter, packages, backend policy and shared thread budget. A completed job adds a record to a private session registry and atomically publishes read-only artifacts under `tools/solves/`. No Agent file, identifier or hash can register a solve.

A single `Model V` can be submitted for exact comparison, passed to the fixed HiGHS or CP-SAT adapter and used in a Lean theorem. The mathematical interpretation lives in `Problem` and `Semantics`. The model's index space maps typed variable keys to finite column ordinals. Library proofs cover validation, flattening, linear expansion, original column values, feasibility and objective preservation. A `Relaxation` can transfer a proved bound or infeasibility back to the original problem. See [modeling in Lean](modeling.md) for executable examples.

## Model binding

`rift model bind --module BaseModel --decl baseModel` streams a source snapshot to the Controller. The host stores the immutable bytes under a content hash, assigns a revision and queues an asynchronous comparison. The host rebuilds the module and its dependencies in a new directory, using read-only trusted imports before any submission. The fixed exporter checks the model declaration and its dependency closure. It runs without executing submitted module initializers at export time.

The host compares the resulting exact rational records with the GMP reader's original projection. Row and column order may differ. Names, domains, direction, objective offset, right-hand sides and all nonzero terms must agree. A successful receipt includes the column permutation. `rift status --json` and the journal expose progress and differences. A subsequent submission supersedes the previous revision. A stopped run marks its unfinished binding as interrupted.

The binding trust boundary includes the reader, compiler, isolated execution, exporter and comparator. In the default mode, the latest revision must pass for the top-level `baseModel`. After exact comparison the resident kernel checks the host-built modules listed in the receipt. The host hashes the declaring module name and the sorted transitive closure of custom declarations used by `baseModel`. This identifies the checked definitions and their data independently of any unrelated proof declarations. A new binding invalidates any pending or verified proof before commitment.

## Controller and Checker

The Controller sends candidate solutions from both tracks to a separate process derived from the MIPLIB Solution Checker. The Checker compares variable assignments with the original model and recomputes the objective using GMP. Only checked feasible candidates can supply the global incumbent.

The Controller tracks bounds and claims, revokes contradictory Adaptive reports and sends feedback to the active turn. It checks Baseline’s own dual against either lane’s best verified solution first. A qualifying Baseline bound, native optimum or consistent Baseline infeasibility or unboundedness result stops the run immediately, including during Replay.

With `--no-verify`, the Controller can commit a consistent, qualifying Adaptive report directly after pending checks. It keeps the `agent_reported` trust level. Adaptive and Observer receive prompts for this mode. RIFT skips Lean setup for the session, the managed Lean solver service, model binding, proof goals and Replay. Candidate checks, Baseline priority and solution injection follow the same rules in both modes.

## Independent Lean Replay

The Controller generates a read-only `RIFTGoal.Gn` module for each distinct active goal. The agent receives one notification as soon as the `.lean` source is available. Compilation runs in parallel with kernel preload. On success, RIFT atomically publishes the read-only `.olean` for both the agent and the host, then changes `preparing` to `awaiting_proof` without another notification. Compilation failures trigger feedback. A change of target or a withdrawal invalidates earlier submissions. `rift proof finish ./olean` freezes the agent’s compiled modules under `artifacts/proofs/<hash>.bin`. The response confirms receipt. The controller continues to process candidates, reports, cancellation and deadlines.

A resident Lean process preloads trusted RIFT and Mathlib dependencies. Its import path excludes the agent workspace. For each attempt it adds the current host goal to a clean trusted environment, reads the submitted objects as data, rejects missing dependencies and duplicate declarations, and replays the custom mathematical declarations together through `Lean.Kernel.Environment.replay`. It checks the conclusion of `theorem solution` against `RIFT.Goal baseModel.denote` by kernel definitional equality. Only explicit, closed and independent solver propositions can precede it. It traverses the theorem’s dependencies to audit axioms. It never runs submitted tactics or replays solver calls.

At solve time the kernel checks the modules and the closed model application. RIFT derives a key from the checked expression and arguments, transitive declarations and data, backend, toolchain and fixed library sources. Calls in a loop can reuse a declaration fingerprint when the frozen module archive and the set of referenced custom declarations are identical. A separate sandboxed Lean process imports the same frozen modules without running initializers. It expands the checked application once using the corresponding fixed serializer. Only that stream goes to the backend. The host retains the module archive under `artifacts/solver-inputs/` and logs each expansion in `model-expansions.jsonl`.

For a conditional proof the kernel verifies the implication. It extracts the application in each premise, checks scalar argument normalization by definitional equality and shares dependency fingerprints across instances. The host checks each key against this session’s records, verifies the archived input, backend model and native result, then compares the required conclusion. Replay never invokes an exporter or solver. Missing or changed applications produce a rejection. Every proof, including one without solver premises, must match the bound `baseModel`. Replay derives its hash from the submitted declarations after kernel checking, without expanding the model again.

The controller matches the goal ID, attempt, snapshot hash, binding revision and model hash before using a verdict. Rejection leaves reports in place and sends the reason to Adaptive. Success commits only after pending candidates and queued reports have been considered. See [result semantics](result-semantics.md) for the exact threshold and trust boundary.

## Observer and terminal UI

Observer uses its own read-only Codex session. It can inspect the Baseline log, Adaptive transcript and workspace, binding receipts and Controller events. It can report model or proof progress even with unchanged bounds. It has no vote in any termination or trust decision.

The [dashboard](configuration.md#terminal-display) reads Controller snapshots. With default verification, a provisional Adaptive dual appears beside the active goal. The main dual and gap use the Baseline bound until an Adaptive proof is accepted. The `--no-verify` comparison mode labels reported claims separately. The proof view follows binding, goal generation, submission and independent checking with or without Observer. The journal distinguishes `binding_updated`, `proof_goal_published`, `proof_goal_ready`, `proof_submitted` and `replay_completed`. JSON and JSON Lines carry the same final provenance.

## Offline case replay

`rift demo` embeds a curated record of the [markshare2 run](reproducibility.md#the-markshare2-run). It feeds 84 time-stamped events through an in-memory Controller and joins them with 75 rounded node readings from the HiGHS log. It never dispatches the resulting actions to a worker or agent. Playback and live solving share the dashboard renderer. Chapter notes and playback controls are local to the demo.

Playback reconstructs the recorded decisions. The independent Lean check took place during the original run. Playback needs no solver, Lean project, model file, login or network connection. It loads no user journal and creates no run directory.

## Repository map

| Component | Responsibility |
| --- | --- |
| `rift` | CLI, dependency setup, Codex sessions, event and result persistence, terminal UI |
| `rift-core` | Controller, claim ledger, bound handling, schemas, and MIPLIB Checker integration |
| `rift-workers` | Native solver adapters and Worker protocol |
| `lean/` | Modeling, semantics, projections, isolated binding and explicit solver adapters |

Historical settings and the evaluated commit are recorded in the [reproducibility guide](reproducibility.md).
