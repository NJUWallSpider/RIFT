# Architecture

RIFT solves one MPS or MPS.GZ model with two concurrent tracks. A Controller combines the results and decides when to stop.

```mermaid
flowchart TD
  M["MPS model"] --> B["Baseline"]
  M --> A["Adaptive · Solve"]
  M --> P["Verifier · Proof"]
  A -->|Source, data and public progress| P
  P -->|rift proof finish| C
  B -->|Bounds and solutions| C["Controller"]
  C -->|Verified improvements for HiGHS MIP| B
  A -->|Reports and rift solve finish| C
  C <-->|Verify solutions| V["MIPLIB Checker"]
  C -->|Status and feedback| A
  C --> R["Result and event log"]
  R --> O["TUI and Observer"]
```

## Baseline

Baseline is a separate process for a pinned native solver. HiGHS is the default. Workers load shared libraries at runtime and report incumbents, bounds, and termination details to the Controller. When [solution injection](configuration.md#highs-solution-injection) is enabled, the Controller sends the content hash of a better, checked Adaptive solution over the HiGHS worker's private stdin. A reader thread loads the immutable SOL file in original column order. At the next MIP user solution callback, the worker supplies the values through `Highs_setCallbackSolution`. HiGHS checks feasibility and updates its incumbent without restarting the tree.

The worker records submissions in `baseline/stdout.log`. A HiGHS progress row marked `X` indicates a user solution. The Controller keeps the original Adaptive claim and only updates Baseline's reported primal bound from independently verified worker reports.

## Adaptive

Adaptive runs two independent Codex sessions under the same model and effort settings. Each has its own workspace. Both share the frozen MPS, a read-only Python environment, Lean 4 and Mathlib.

1. Agent 1 works in `adaptive/workspace/`. It binds the original MPS to executable Lean data, searches for a solution, submits reports and proves a global bound, infeasibility or unboundedness. It sends `rift solve finish` as soon as it obtains the global conclusion and can continue writing its Lean proof.
2. Verifier (Agent 2) works in `proof/workspace/`. A one-way mirror under `peer/` provides code, data, compiled modules, public messages in `PROGRESS.md` and command results in `TOOL_RESULTS.jsonl`. Agent 2 implements `expand(S)`, proves both directions of feasibility and objective preservation, and imports Agent 1's actual theorem. It sends `rift proof finish` when done.

Agent 2 lists sources in `expand.files` and increments the integer in `expand.ready`. RIFT recompiles these inputs in a fresh directory inside its sandbox. It compares the expanded rows and columns with the exact rational output of the MIPLIB reader and writes `expand-check-N.txt`. A ranged row with distinct endpoints becomes two rows with suffixes `:lower` and `:upper`. The feedback is advisory.

RIFT uses Codex Goals to continue the task across turns. Adaptive can inspect the current status and submit candidate solutions or evidence-backed global claims. The Controller can return conflicts and revoke affected claims. [Tool and network settings](configuration.md#tool-permissions-and-remote-inference)

### Lean proof goals

Agent 1 chooses the goal and can revise it or its bound until proof handoff, including after `rift solve finish`. It exports the current structured theorem from `Result.lean`. For a global bound it also exports a top-level `def b : ℚ` in original objective units. The chosen bound must close the configured relative gap against a checked solution. A feasible point attaining the bound is optional.

Agent 2 imports `RIFT.Goals` and the latest `Result`. The read-only Lean library defines feasibility and the objective for `RIFT.Sparse`. The final theorem `rift_result` has one of three conclusions.

| Conclusion | Meaning |
| --- | --- |
| `RIFT.globalBound expanded b` | Every feasible objective is at least `b` for minimization or at most `b` for maximization. |
| `RIFT.infeasible expanded` | No assignment is feasible. |
| `RIFT.unbounded expanded` | For every real threshold, some feasible objective strictly improves on it. |

Agent 2 rebuilds affected modules after revisions and runs `#check_rift_result` and `#print axioms rift_result` in Lean. The first command checks the theorem's signature, including a direct reference to `b` for a global bound. It permits explicit proof premises. Review any solver premises, the versions of the imported sources and the numerical gap separately. The Controller neither selects the target nor replays the proof.

## Controller and Checker

The Controller sends candidate solutions from both tracks to a separate process derived from the MIPLIB Solution Checker. The Checker compares variable assignments with the original model and recomputes the objective using GMP. Only checked feasible candidates can supply the global incumbent.

The Controller tracks provisional mathematical conclusions while both agents continue to work. It accepts the two finish commands in either order and records the first timestamp for each. The second distinct command immediately starts finalization, even with pending verifications. Time limits, cancellations and failures can still stop the session. [Result semantics](result-semantics.md)

## Observer and terminal UI

Observer reads the Baseline log, both agent transcripts and both workspaces with read-only access. Verifier activity can trigger a report even when the bounds stay fixed. The TUI displays the current bounds and gap alongside Baseline, Adaptive and Verifier. The journal records an `expansion_check` event with `check.revision` and `check.status` for each check update. A `passed` result records data agreement for that revision. Only the separate `rift proof finish` signal records Verifier's completion. The Controller owns the mathematical state and termination decisions. JSON and JSON Lines provide the same result provenance for automation.

## Repository map

| Crate | Responsibility |
| --- | --- |
| `rift` | CLI, dependency setup, Codex sessions, event and result persistence, terminal UI |
| `rift-core` | Controller, claim ledger, bound handling, schemas, and MIPLIB Checker integration |
| `rift-workers` | Native solver adapters and Worker protocol |

Historical settings and the evaluated commit are recorded in the [reproducibility guide](reproducibility.md).
