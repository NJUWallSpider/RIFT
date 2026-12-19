# Result semantics

A RIFT result records the Controller's conclusion and the evidence available when it stopped. For any decision that depends on a global bound, optimality, infeasibility, or unboundedness, read the source and trust fields together with the status. [Result schema v3](../schemas/result-v3.json)

## Trust levels

| Value | What RIFT checked |
| --- | --- |
| `miplib_verified` | The MIPLIB Checker accepted the assignments on the input model within its feasibility and integrality tolerances and recomputed the objective. This supports a feasible solution and its objective value. |
| `solver_reported` | A native solver reported the bound or mathematical conclusion. |
| `agent_reported` | Adaptive supplied a claim or completion signal. Global claims carry evidence. The finish signal itself carries none. |
| `null` | The field has no applicable trust value, for example when no incumbent exists or a time limit stopped the run. |

The Checker uses a linear feasibility tolerance of `1e-6` and an integrality tolerance of `1e-5`, following the 2026 Land–Doig MIP Competition protocol. It verifies variable bounds, row constraints, integrality, and the recomputed objective. A feasible solution supplies a primal bound. A global dual bound or an infeasibility or unboundedness claim requires separate reasoning. [Checker and tolerances](https://www.mixedinteger.org/2026/competition/#solution-checker)

## Completion and trust

**Baseline can finish independently.** When its own dual bound meets the configured tolerance against the best MIPLIB-checked solution from either lane, the Controller stops the run. It also accepts a consistent Baseline infeasibility or unboundedness report immediately. The displayed gap uses the best active dual from either lane. If a checked primal is 100, Baseline's lower bound is 90 and Adaptive's is 100, the display shows 0% but the Baseline gap is still 10%.

**Adaptive sends one `rift proof finish` signal.** It stops both lanes immediately, even if the current model binding is pending or failed. The Controller retains an available mathematical conclusion and its trust. If the accepted reports do not determine a result, it records `optimal` with `termination.trust = agent_reported` and `termination.detail = "rift proof finish"`. The measured gap and bounds remain unchanged. For example, a minimization run with a checked objective of 100 and a lower bound of 80 still reports 20%. If both bounds are missing, the gap is `unknown` and the numeric fields are `null`.

A passing binding confirms that an immutable model snapshot agrees with the original MPS under the fixed projection. The Controller does not independently check a final Lean proof or certify solver evidence. Review `adaptive/workspace/`, `bindings/<revision>/receipt.json`, `artifacts/model-sources/` and the event journal when assessing a claim. [Modeling and binding](modeling.md)

## Read a result

| Field | Meaning |
| --- | --- |
| `proof_finished_ms` | Time from solve start to the accepted finish signal, or `null` if another condition ended the run. |
| `binding` | Latest revision, module, declaration, snapshot hash, status and diagnostic, or `null` when there was no submission. |
| `status` and `termination.reason` | The Controller's final reason for stopping. |
| `primal_bound`, `primal_source`, `primal_trust` | The best checked objective, the track that supplied the candidate, and its trust. |
| `dual_bound`, `dual_source`, `dual_trust` | The active global bound, its source track, and its trust. |
| `relative_gap` and `gap.kind` | The finite gap when known and a discriminator for finite, infinite, or unknown gaps. |
| `termination.trust`, `termination.supporting_claims` | Trust and claim IDs behind the final decision. Use the IDs to find the underlying events in `events.jsonl`. |
| `solution_artifact` and `solution_hash` | The checked incumbent relative to the session directory and its artifact hash, when available. |
| `baseline`, `adaptive`, `statistics` | Per-track outcomes and run statistics, including reported model-token usage where available. |

For finite compatible bounds, the relative gap is the distance between them divided by the absolute primal value, with equal bounds giving a zero gap. If the primal value is zero and the bounds differ, the gap can be infinite. Missing bounds or unresolved conflicts can yield an unknown gap. Use `gap.kind` to distinguish those cases when `relative_gap` is `null`.

- `optimal` can reflect a gap within `--relative-gap` (default `0.0001`, or 0.01%), a native optimality report within numerical roundoff or the [Adaptive completion fallback](#completion-and-trust). Inspect the termination fields and actual bounds.
- `infeasible` and `unbounded` reflect an accepted solver or Adaptive claim. Inspect `termination.trust` for its origin.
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

If Adaptive supplies the closing bound and finishes before Baseline reaches its own tolerance, `dual_source` is `"adaptive"` and `dual_trust` and `termination.trust` are `"agent_reported"`. A checked solution in the same result still has `"miplib_verified"` primal trust.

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
