# Result semantics

A RIFT result records the Controller's conclusion and the evidence available when it stopped. For any decision that depends on a global bound, optimality, infeasibility, or unboundedness, read the source and trust fields together with the status. [Two-lane schema v3](../schemas/result-v3.json) · [Adaptive-only schema v4](../schemas/result-v4.json)

## Trust levels

| Value | What RIFT checked |
| --- | --- |
| `miplib_verified` | The MIPLIB Checker accepted the assignments on the input model within its feasibility and integrality tolerances and recomputed the objective. This supports a feasible solution and its objective value. |
| `solver_reported` | A native solver reported the bound or mathematical conclusion. |
| `agent_reported` | Adaptive reported a global bound, infeasibility or unboundedness. Only `--no-verify` allows these reports to end a run directly. |
| `lean_replayed` | Lean Replay verified the current goal on the model bound to the input MPS. |
| `null` | The field has no applicable trust value, for example when no incumbent exists or a time limit stopped the run. |

The Checker uses a linear feasibility tolerance of `1e-6` and an integrality tolerance of `1e-5`, following the 2026 Land–Doig MIP Competition protocol. It verifies variable bounds, row constraints, integrality, and the recomputed objective. A feasible solution supplies a primal bound. A global dual bound or an infeasibility or unboundedness claim requires separate reasoning. [Checker and tolerances](https://www.mixedinteger.org/2026/competition/#solution-checker)

## Completion and trust

**Adaptive alone.** Results and session manifests use version 4 only in this mode. The report protocol remains at v3. With `--no-baseline`, `baseline.status` is `disabled`, its backend and bounds are null, and no Baseline worker contributes to the result. Adaptive can still invoke solvers under its backend policy. With verification enabled, a reported bound in `adaptive.dual_bound` can remain provisional even when the checked objective matches a known optimum. A top-level `dual_bound` with `dual_trust = "agent_reported"` is also provisional. Check `termination.trust` and `proof.status` before counting a solve.

**Baseline can finish independently.** When its own dual meets the configured tolerance against the best MIPLIB-checked solution from either lane, the controller stops immediately. The existing native optimality rule and consistent infeasibility or unboundedness reports also take priority over any pending proof. In the default mode, the dashboard separates a pending Adaptive claim from the dual bound used to display the gap. View `5` shows the current goal and evidence. Baseline termination uses its own bound and `solver_reported` trust.

HiGHS may omit matrix entries with absolute value at or below its `small_matrix_value` tolerance of `1e-12`. The Baseline log retains the warning and the worker continues. Solver-reported bounds and conclusions reflect this tolerance. The MIPLIB Checker still checks candidate solutions against the original input.

When the controller has closed claim admission, a pending Baseline claim can no longer affect the decision. The worker exits as `cancelled` in this case. Worker or protocol errors still count as failures.

**Comparison runs with `--no-verify`.** The controller can accept a consistent Adaptive mathematical report after pending candidate checks and queued conflicts are resolved. The same decimal gap threshold applies. The reported dual is retained, so a report of 100 against a checked primal of 100 gives gap zero. When the report ends the run, `termination.trust` is `agent_reported`. The mathematical conclusion needs independent review. Baseline can still win with `solver_reported` trust.

Use `no_verify` in `result.json` to group runs, including those won by Baseline. The same flag appears in the manifest under `controller` and in the saved configuration under `solver`. When comparing historical releases, check the recorded version if the flag is absent. With `no_verify = true`, `proof.status` stays `idle`, `proof.attempts` stays zero and both `binding` and `proof_finished_ms` are null.

**By default Adaptive needs a passed binding and a verified goal.** A mathematical report can trigger a goal once a verified primal and the reported dual meet the gap limit, or when Adaptive reports consistent infeasibility or unboundedness. The controller computes the weakest qualifying dual from canonical decimal values with exact rational arithmetic. For verified primal `P` and relative tolerance `ε`, minimization uses `P − ε|P|` and maximization uses `P + ε|P|`. The latter is negated for the minimization-oriented Lean goal. Zero primal or zero tolerance requires exact closure. For example, a minimization report of 100 against a primal of 100 at tolerance 0.0001 yields the goal `IsLowerBound P (9999 / 100 : ℝ)` on the Lean problem `P`. The accepted dual is 99.99, the gap is 0.0001, and `adaptive.dual_bound` retains 100.

After `binding.status` reaches `passed` for `baseModel`, `rift proof finish ./olean` submits compiled modules. A rejected proof leaves the report provisional and allows a corrected submission. The controller ignores stale results and rechecks conflicts before committing. Only an accepted current goal sets `proof_finished_ms`. A timeout or cancellation can leave provisional reports in the result.

**Binding diagnostics.** In `bindings/<revision>/receipt.json`, `exporter` identifies the host executable. Successful expansion requires `exporter` and `model_execution` to both be `native`. Compilation or loading failure leaves `model_execution` unset. See `detail` and `compile.log` for the error. The same Rust comparator checks every expansion against the original model, regardless of file size. It indexes rows by name and compares their sparse coefficients using exact rational arithmetic.

**Scope of verification.** The host rebuilds the model from a frozen source snapshot and compares its expansion to the original MPS using exact rational arithmetic. The kernel checks `solution` against `RIFT.Goal baseModel.denote`. The controller requires `proof.replay.binding_revision` and `proof.replay.base_model_hash` to match the latest passed `binding.revision` and `binding.base_model_hash`. The hash covers the defining module name, `baseModel` and its transitive custom declarations, including data. The axiom audit permits `propext`, `Classical.choice`, `Quot.sound` and recognized computation axioms generated by `native_decide`, `decide +native` or `bv_decide`. The first two check `decide P = true`. The last checks `verifyBVExpr expr cert = true`. It trusts the computation and Lean toolchain. It does not recompute native results or defend against maliciously constructed binary objects. Inspect `proof.replay.native_axioms`, `artifacts/proofs/`, `bindings/` and the event journal. [Modeling and binding](modeling.md)

**Solver dependence.** On success, `proof.replay.solver_premise_count` is zero for a proof independent of solvers. Otherwise Lean checked an implication. RIFT matched each premise to a managed solve from this session. `solver_dependencies` lists the argument positions, required values, normalized bounds, versions, statuses, hashes and request IDs. Each ID locates a read-only record in `tools/solves/`. `model_key` identifies the checked application and dependencies. `snapshot_hash` names the solve-time module archive. `registration_ms` and `expansion_ms` are one-time solve costs. `solver_check_ms` measures the subsequent identity and receipt checks. Replay performs zero expansions, including on the first attempt.

Only a global bound supports a bound premise. A minimum requires `B ≥ L` and a maximum requires `−B ≥ L`, including offsets. RIFT compares exact fractions. For an optimal continuous LP it uses HiGHS row multipliers with the original rational rows and variable bounds, and declines a bound if a required endpoint is infinite. MIP and CP-SAT bounds rely on the pinned solver, adapter, numerical conversions and their tolerances. Exact storage of a binary64 result preserves those limitations. Qualitative claims require an explicit infeasible or unbounded result. A time limit alone proves neither.

## A report can survive a timeout

Read `termination.reason` and `termination.trust` first. The raw `dual_bound` and `relative_gap` in a v3 result can include a provisional claim. For example, a minimization run can time out with a checked objective of 4, `dual_bound = 3.2`, `dual_trust = "agent_reported"` and `relative_gap = 0.2`. The solution is usable. With `no_verify = false`, the 20% describes the report alone. Use the available `baseline.dual_bound` for the displayed gap, or show an unknown gap when the bound is absent, the evidence is incomplete or a conflict is unresolved. In `--no-verify` mode explicitly label the reported gap as unverified.

A `verified` proof with a null `proof_finished_ms` is awaiting a controller decision. During the demo, the Agent reports 1 against a checked objective of 1. The current lower bound stays at 0 until the controller accepts the proof of 0.9999. The certified gap is then 0.01%. Use the stored certified gap to avoid rounding errors.

## Read a result

| Field | Meaning |
| --- | --- |
| `proof` | Status, goal ID, module, theorem, kind, exact normalized target, attempts, last error, snapshot hash and timings. `source_ms` measures time to publish the source. `goal_ms` includes background compilation through publication of the importable module. `preload_ms` measures independent kernel startup. `replay` records checked modules and native axioms. `native_decide_recomputed` is false. |
| `proof_finished_ms` | Time from solve start to controller acceptance of the current proof, otherwise `null`. |
| `binding` | Latest revision, module, declaration, source snapshot hash, checked model hash when available, status and diagnostic, or `null` when there was no submission. |
| `status` and `termination.reason` | The Controller's final reason for stopping. |
| `primal_bound`, `primal_source`, `primal_trust` | The best checked objective, the track that supplied the candidate, and its trust. |
| `dual_bound`, `dual_source`, `dual_trust` | The active global bound, its source track, and its trust. |
| `relative_gap` and `gap.kind` | The finite gap when known and a discriminator for finite, infinite, or unknown gaps. |
| `termination.trust`, `termination.supporting_claims` | Trust and claim IDs behind the final decision. Use the IDs to find the underlying events in `events.jsonl`. |
| `solution_artifact` and `solution_hash` | The checked incumbent relative to the session directory and its artifact hash, when available. |
| `baseline`, `adaptive`, `statistics` | Per-track outcomes and run statistics, including reported model-token usage where available. |
| `adaptive.goal` | Present only after Codex reports `blocked`. Tracks the goal state (`blocked`, `resuming`, or `active`), block and resume counts, timing, the latest recovery trigger and any error. `adaptive.status` still describes the lane process. |

After the first block, RIFT waits for the turn and outstanding checks and solves to finish, then requests one retry in the same thread. Further retries require progress, such as a new proof goal, a rejected proof, a binding result, a claim change or an improved effective bound from Baseline. The first bound qualifies. Later improvements accumulate from the start of the block and must reach `max(1, |previous bound|) × max(gap tolerance, 0.0001)`. A resume counts only when a new turn starts. Baseline can still finish immediately. If Baseline has exited and there is no pending work or reason to retry, RIFT ends the search as `exhausted` or `resource_limit`.

For finite compatible bounds, the relative gap is the distance between them divided by the absolute primal value, with equal bounds giving a zero gap. If the primal value is zero and the bounds differ, the gap can be infinite. Missing bounds or unresolved conflicts can yield an unknown gap. Use `gap.kind` to distinguish those cases when `relative_gap` is `null`.

- `optimal` reflects the configured gap (default `0.0001`, or 0.01%) or a native optimality report within numerical roundoff.
- `infeasible` and `unbounded` come from Baseline, a verified Lean goal, or an Adaptive report in a `--no-verify` run. Inspect `termination.trust` for the origin.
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

## Batch analysis

Run this from the extracted archive or source root with Python 3. The [example](../examples/read-results.py) uses only the standard library and accepts v3 and v4. Give it a common target as a fraction. To use the original tolerance for a run, read `controller.relative_gap_limit` in its `manifest.json`. When comparing runs with different targets, group them first.

```bash
python3 examples/read-results.py --target-gap 0.0001 examples/results/*.json
```

| Recorded case | Checked objective | Gap used for the target | Target met |
| --- | ---: | --- | --- |
| [Timed out before a solution](../examples/results/timeout-no-solution.json) | none | unknown | no |
| [Timed out with an incumbent](../examples/results/timeout-with-solution.json) | 4 | unknown | no |
| [Timed out with a reported gap of zero](../examples/results/timeout-unproved-gap.json) | 4 | unknown, pending proof | no |

These anonymized fixture results demonstrate how to interpret saved evidence. The example produces one JSON line per result. It counts an optimal target only when a checked candidate, a supported bound, a qualifying gap and a solver or Lean decision agree. An `agent_reported` bound remains outside this metric, even with `--no-verify`. Infeasibility and unboundedness are separate outcomes. Use `status` for those categories. An exit code of 0 can also mean `time_limit`.

The script reads local results you already trust. It does not validate files or verify proofs. Use `rift runs show ID` to read the run with its matching manifest. It checks recorded relationships, including the session, original model, proof goal, current binding and solver dependencies. This does not authenticate the producer of a copied directory.

## Verify a feasible solution

A batch solve can write a final JSON file or stream events as JSON Lines.

```sh
rift solve examples/first.mps --no-tui --format json --output first-result.json
rift solve examples/first.mps --no-tui --format jsonl > first-events.jsonl
```

A completed JSONL stream ends with a `session_finished` event containing the final result. The session directory holds the full journal and result if a reader stops consuming stdout early. For a completed solve, exit code 0 includes outcomes such as `optimal` and `time_limit`. Cancellation returns 130, and a result of `inconsistent` or `error` returns 2. Launch and usage errors can also exit with a nonzero code. Use the JSON status to make decisions in scripts.

After the primary file is committed, RIFT flushes text or JSON, or finishes its bounded attempt to publish the terminal JSONL event, before optional Mathlib maintenance. The result's `elapsed_seconds` and `cleanup_seconds` exclude this later cache work. Read a full object or the final event to start processing immediately. Reading to EOF can take longer. Set `RIFT_MATHLIB_POSTFETCH=0` to skip the refresh. [Import cache](installation.md)

`--output` requests an extra copy. Its parent directory must exist, and the destination must differ from the input, including links to it. RIFT checks this before preparing dependencies. An existing regular copy can be replaced. If the destination becomes unavailable during the solve, stderr gives the session ID, failure and path to the primary `result.json`. Read that file or the normal JSON or JSONL output. Copy the saved file after fixing the destination to avoid another solve. An export failure returns 1, with 130 and 2 taking precedence. Failure to save the primary result returns an error and emits no `session_finished` event.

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

Expect `accepted: true`, `trust: "miplib_verified"`, and `quality.objective: 4.0`. The MIPLIB SOL format starts with `=obj= 4` and then has one variable and value per line. Any omitted variable is assigned zero. For another run, supply the original MPS or MPS.GZ and the solution at `solution_artifact`. Check that the returned `model_id` matches the one in `result.json`. With [input archiving](configuration.md#run-storage) enabled, the same input also appears at `input/model.mps` or `input/model.mps.gz`.

The session also saves the effective `config.toml` and a `manifest.json` identifying the Worker, shared library, prompts, and Adaptive environment. Keep these with `events.jsonl` if you need to audit a result.

## Validate a global conclusion

For a decision that depends on a global conclusion, trace `termination.supporting_claims` back to the evidence. Confirm that the evidence applies to the original, unrestricted model and uses compatible numerical tolerances. Reproduce the bound with an independent solver where possible, or review and replay the supplied mathematical proof under your own acceptance criteria.

Of the 236 accepted finishes on MIPLIB 2017 Benchmark v2, 125 used the Baseline solver's global conclusion and 111 relied on an independently checked Adaptive proof. Credit follows the decisive global claim even when the other lane found the best feasible solution. [Experimental protocol](reproducibility.md#benchmark-protocol) · [The markshare2 example](reproducibility.md#the-markshare2-run)
