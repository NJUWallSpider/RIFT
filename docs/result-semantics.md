# Result semantics

A RIFT result records the Controller's conclusion and the evidence available when it stopped. For any decision that depends on a global bound, optimality, infeasibility, or unboundedness, read the source and trust fields together with the status. [Result schema v3](../schemas/result-v3.json)

## Trust levels

| Value | What RIFT checked |
| --- | --- |
| `miplib_verified` | The MIPLIB Checker accepted the assignments on the input model within its feasibility and integrality tolerances and recomputed the objective. This supports a feasible solution and its objective value. |
| `solver_reported` | A native solver reported the bound or mathematical conclusion. |
| `agent_reported` | Adaptive reported a provisional global bound, infeasibility or unboundedness. |
| `lean_replayed` | Lean Replay verified the current proof goal on the submitted Lean model. |
| `null` | The field has no applicable trust value, for example when no incumbent exists or a time limit stopped the run. |

The Checker uses a linear feasibility tolerance of `1e-6` and an integrality tolerance of `1e-5`, following the 2026 Land–Doig MIP Competition protocol. It verifies variable bounds, row constraints, integrality, and the recomputed objective. A feasible solution supplies a primal bound. A global dual bound or an infeasibility or unboundedness claim requires separate reasoning. [Checker and tolerances](https://www.mixedinteger.org/2026/competition/#solution-checker)

## Completion and trust

**Baseline can finish independently.** When its own dual meets the configured tolerance against the best MIPLIB-checked solution from either lane, the controller stops immediately. The existing native optimality rule and consistent infeasibility or unboundedness reports also take priority over any pending proof. During search, a stronger Adaptive report can improve the displayed gap. Baseline termination uses its own bound and `solver_reported` trust.

**Adaptive needs a verified goal.** A mathematical report can trigger a goal once a verified primal and the reported dual meet the gap limit, or when Adaptive reports consistent infeasibility or unboundedness. The controller computes the weakest qualifying dual from canonical decimal values with exact rational arithmetic. For verified primal `P` and relative tolerance `ε`, minimization uses `P − ε|P|` and maximization uses `P + ε|P|`. The latter is negated for the minimization-oriented Lean goal. Zero primal or zero tolerance requires exact closure. For example, a minimization report of 100 against a primal of 100 at tolerance 0.0001 yields the goal `IsLowerBound P (9999 / 100 : ℝ)` on the Lean problem `P`. The accepted dual is 99.99, the gap is 0.0001, and `adaptive.dual_bound` retains 100.

`rift proof finish ./olean` submits compiled modules. A rejected proof leaves the report provisional and allows a corrected submission. The controller ignores stale results and rechecks conflicts before committing. Only an accepted current goal sets `proof_finished_ms`. A timeout or cancellation can leave provisional reports in the result.

**Scope of verification.** Replay checks the closed theorem `solution` on the supplied `baseModel.denote`. A separate binding check can confirm that a source snapshot agrees with the MPS. Replay does not link that source snapshot to the proof or accept solver receipts as hypotheses. The axiom audit permits `propext`, `Classical.choice`, `Quot.sound` and recognized `native_decide` computation axioms. It trusts the computation and Lean toolchain. It does not recompute native results or defend against maliciously constructed binary objects. Inspect `proof.replay.native_axioms`, `artifacts/proofs/`, `bindings/` and the event journal. [Modeling and binding](modeling.md)

## Read a result

| Field | Meaning |
| --- | --- |
| `proof` | Status, goal ID, module, theorem, kind, exact normalized target, attempts, last error, snapshot hash and timings. `replay` records checked modules and native axioms. `native_decide_recomputed` is false. |
| `proof_finished_ms` | Time from solve start to controller acceptance of the current proof, otherwise `null`. |
| `binding` | Latest revision, module, declaration, snapshot hash, status and diagnostic, or `null` when there was no submission. |
| `status` and `termination.reason` | The Controller's final reason for stopping. |
| `primal_bound`, `primal_source`, `primal_trust` | The best checked objective, the track that supplied the candidate, and its trust. |
| `dual_bound`, `dual_source`, `dual_trust` | The active global bound, its source track, and its trust. |
| `relative_gap` and `gap.kind` | The finite gap when known and a discriminator for finite, infinite, or unknown gaps. |
| `termination.trust`, `termination.supporting_claims` | Trust and claim IDs behind the final decision. Use the IDs to find the underlying events in `events.jsonl`. |
| `solution_artifact` and `solution_hash` | The checked incumbent relative to the session directory and its artifact hash, when available. |
| `baseline`, `adaptive`, `statistics` | Per-track outcomes and run statistics, including reported model-token usage where available. |

For finite compatible bounds, the relative gap is the distance between them divided by the absolute primal value, with equal bounds giving a zero gap. If the primal value is zero and the bounds differ, the gap can be infinite. Missing bounds or unresolved conflicts can yield an unknown gap. Use `gap.kind` to distinguish those cases when `relative_gap` is `null`.

- `optimal` reflects the configured gap (default `0.0001`, or 0.01%) or a native optimality report within numerical roundoff.
- `infeasible` and `unbounded` come from Baseline or a verified Lean goal. Inspect `termination.trust` for the origin.
- `time_limit`, `resource_limit`, `cancelled`, and `exhausted` can return a checked incumbent. These describe how the search stopped.
- `inconsistent` indicates conflicting solver information at termination. `error` records a failed run. Inspect the journal and any detail in the result.

For example, the first example model ends with the following fields.

```json
{
  "status": "optimal",
  "primal_bound": 4.0,
  "dual_bound": 4.0,
  "relative_gap": 0.0,
  "primal_source": "baseline",
  "primal_trust": "miplib_verified",
  "dual_source": "baseline",
  "dual_trust": "solver_reported"
}
```

When a verified Adaptive bound ends the run, `dual_source` is `"adaptive"` and both `dual_trust` and `termination.trust` are `"lean_replayed"`. The checked solution retains `"miplib_verified"` trust.

## Verify a feasible solution

A batch solve can write a final JSON file or stream events as JSON Lines.

```sh
rift solve examples/first.mps --no-tui --format json --output first-result.json
rift solve examples/first.mps --no-tui --format jsonl > first-events.jsonl
```

A completed JSONL stream ends with a `session_finished` event containing the final result. The session directory holds the full journal and result if a reader stops consuming stdout early. For a completed solve, exit code 0 includes outcomes such as `optimal` and `time_limit`. Cancellation returns 130, and a result of `inconsistent` or `error` returns 2. Launch and usage errors can also exit with a nonzero code. Use the JSON status to make decisions in scripts.

RIFT stores each run under `runs/<session_id>/` in its [data directory](configuration.md#paths-and-defaults). In text mode the CLI prints the path to `result.json` after you leave the TUI. The result provides `session_id`, and `solution_artifact` points to the best solution when present. For the example above, locate the session and verify the solution with these commands.

```sh
rift_run_id=$(python3 -c 'import json; print(json.load(open("first-result.json"))["session_id"])')
case "$(uname -s)" in
  Darwin) rift_default_data="$HOME/Library/Application Support/rift" ;;
  Linux) rift_default_data="${XDG_DATA_HOME:-$HOME/.local/share}/rift" ;;
esac
rift_session="${RIFT_DATA_DIR:-$rift_default_data}/runs/$rift_run_id"

rift verify examples/first.mps "$rift_session/artifacts/solutions/best.sol"
less "$rift_session/events.jsonl"
```

Expect `accepted: true`, `trust: "miplib_verified"`, and `quality.objective: 4.0`. The MIPLIB SOL format starts with `=obj= 4` and then has one variable and value per line. Any omitted variable is assigned zero. For another run, use its corresponding input, archived as `input/model.mps` or `input/model.mps.gz`, and the path reported in `solution_artifact`.

The session also saves the effective `config.toml` and a `manifest.json` identifying the Worker, shared library, prompts, and Adaptive environment. Keep these with `events.jsonl` if you need to audit a result.

## Validate a global conclusion

For a decision that depends on a global conclusion, trace `termination.supporting_claims` back to the evidence. Confirm that the evidence applies to the original, unrestricted model and uses compatible numerical tolerances. Reproduce the bound with an independent solver where possible, or review and replay the supplied mathematical proof under your own acceptance criteria.

The paper's 225 solved instances passed a separate post-run review of the experimental records. RIFT reported 227 successful terminations in that run, and two failed the paper's acceptance criteria. The experimental count reflects the outcome of that review. [Reproducibility](reproducibility.md)
