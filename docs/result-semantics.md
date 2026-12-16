# Result semantics

A RIFT result records the Controller's conclusion and the evidence available when it stopped. For any decision that depends on a global bound, optimality, infeasibility, or unboundedness, read the source and trust fields together with the status. [Result schema v3](../schemas/result-v3.json)

## Trust levels

| Value | What RIFT checked |
| --- | --- |
| `miplib_verified` | The MIPLIB Checker accepted the assignments on the input model within its feasibility and integrality tolerances and recomputed the objective. This supports a feasible solution and its objective value. |
| `solver_reported` | A native solver reported the bound or mathematical conclusion. |
| `verift_accepted` | A controlled VERIFT worker checked the original-model claim under the recorded policy. Inspect the actual kernel, native, and solver dependencies. |
| `agent_reported` | An Adaptive report in the journal, or a historical v2 result. In v3 this cannot support a successful final decision. |
| `null` | The field has no applicable trust value, for example when no incumbent exists or a time limit stopped the run. |

The Checker uses a linear feasibility tolerance of `1e-6` and an integrality tolerance of `1e-5`, following the 2026 Land–Doig MIP Competition protocol. It verifies variable bounds, row constraints, integrality, and the recomputed objective. A feasible solution supplies a primal bound. A global dual bound or an infeasibility or unboundedness claim requires separate reasoning. [Checker and tolerances](https://www.mixedinteger.org/2026/competition/#solution-checker)

## Read a result

| Field | Meaning |
| --- | --- |
| `status` and `termination.reason` | The Controller's final reason for stopping. |
| `primal_bound`, `primal_source`, `primal_trust` | The best checked objective, the track that supplied the candidate, and its trust. |
| `dual_bound`, `dual_source`, `dual_trust` | The final supported bound, its actual source, and its trust. |
| `relative_gap` and `gap.kind` | The finite gap when known and a discriminator for finite, infinite, or unknown gaps. |
| `termination.trust`, `termination.supporting_claims` | Trust and claim IDs behind the final decision. Use the IDs to find the underlying events in `events.jsonl`. |
| `solution_artifact` and `solution_hash` | The checked incumbent relative to the session directory and its artifact hash, when available. |
| `baseline`, `adaptive`, `statistics` | Per-track outcomes and run statistics, including reported model-token usage where available. |

For finite compatible bounds, the relative gap is the distance between them divided by the absolute primal value, with equal bounds giving a zero gap. If the primal value is zero and the bounds differ, the gap can be infinite. Missing bounds or unresolved conflicts can yield an unknown gap. Use `gap.kind` to distinguish those cases when `relative_gap` is `null`.

- `optimal` and `gap_limit` require a checked incumbent and either sufficient native evidence or a sufficient certified bound. A candidate gap of zero can coexist with an open proof request.
- `infeasible` requires a native infeasibility conclusion or a verified infeasibility claim. Only a conclusive native result can establish `unbounded`. Neither result has a finite primal, dual or gap.
- `time_limit`, `resource_limit`, `cancelled` and `exhausted` can retain a checked incumbent and an available native bound. Unverified Adaptive bounds remain in the history.
- `inconsistent` identifies conflicting trusted information. A failed proof attempt alone cannot refute a claim. `error` records a failed run.

`termination.basis` identifies `baseline`, `verift` or `stop`. Only a decision using verified evidence has `proof.status = verified`. A native success uses `not_required`. Unfinished or unsuccessful attempts use `not_verified`. For a decisive independent submission, `proof.goal.trigger` and `issued_seq` identify the `proof_offered` event. Its `anchor` is null because the claim is independent of any incumbent. Lane fields are historical summaries. Use the top-level values for the final decision.

`exact` preserves rational objective values, gap and limit as strings. Native solver numbers retain their IEEE-754 bits and use shortest round-trip decimal conversion. In the native path, a compatible numerical crossing can be corrected to the incumbent. The original bits remain available. Rational proof claims are never corrected. The linear and integer feasibility tolerances do not enlarge the requested gap. `strict_primal` records whether the incumbent also passed zero-tolerance checks. Only strict witnesses can trigger machine refutation.

If a floating incumbent crosses a certified dual bound by at most `max(1e-7, 1e-14 × max(|primal|, |dual|))`, the Controller prefers a strictly feasible solution attaining the certified value, including one superseded in the same lane. Otherwise the small crossing counts as zero gap for the decision. Both original values remain in `exact` and `strict_primal` remains false in this case. A positive gap still needs to meet the requested limit. A strict witness contradicting a certified bound always yields `inconsistent`.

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

If Adaptive supplies a checked incumbent of 1000 and reports a lower bound of 1000, an independent native bound of 999.95 already suffices for a 0.0001 relative gap limit. The decision reports `gap_limit`, `dual_source = baseline` and gap 0.00005. If certification is needed instead, the fixed request is 999.9. A verified lower bound of 1000 would permit an optimal decision with `dual_source = verift`.

## Verify a feasible solution

A batch solve can write a final JSON file or stream events as JSON Lines.

```sh
rift solve examples/first.mps --no-tui --format json --output first-result.json
rift solve examples/first.mps --no-tui --format jsonl > first-events.jsonl
```

A completed JSONL stream ends with a `session_finished` event containing the final result. The session directory holds the full journal and result if a reader stops consuming stdout early. For a completed solve, exit code 0 includes outcomes such as `gap_limit` and `time_limit`. Cancellation returns 130, and a result of `inconsistent` or `error` returns 2. Launch and usage errors can also exit with a nonzero code. Use the JSON status to make decisions in scripts.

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

~~~sh
rift replay "$rift_session/review" --model examples/first.mps
~~~

Pass the complete run directory or its `review/` subdirectory and an independently supplied original file. RIFT checks the model hash, reconstructs the decision in journal order and reruns the Checker for the final and goal-anchor solutions. A VERIFT decision also requires the matching approved policy and toolchain, and an independent `replay --reuse off` from empty state. RIFT compares the conclusion and dependencies. Warm-cache timings and execution IDs may change.

A native replay checks the stored record, assignments and stopping rule while continuing to trust the native solver for its global assertion. The package does not authenticate its publisher. Independently confirm the origin and identity of any native result. `review/` contains the model, so handle it as sensitive data.

The paper's 225 solved instances passed a separate post-run review of the experimental records. RIFT reported 227 successful terminations in that run, and two failed the paper's acceptance criteria. The experimental count reflects the outcome of that review. [Reproducibility](reproducibility.md)
