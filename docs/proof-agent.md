# RIFT Proof Agent

Proof is an asynchronous service for finite Adaptive dual bounds. It runs one independent Codex session per solve, processes one task at a time, and uses Lean to check a proof or a feasible counterexample on the original model.

## Install and check

Use Ubuntu 24.04 or a compatible Linux environment with Bubblewrap user namespaces, including WSL 2 when Bubblewrap works inside the distribution. Install the [RIFT build dependencies](installation.md#build-from-source), `bubblewrap`, Git, and [Elan](https://github.com/leanprover/elan). Run `rift setup` and `rift login` using the same RIFT data directory you intend to use for the solve.

From a source checkout, build the Lean library with the pinned toolchain and dependency lockfile. The cache command fetches the transitive Mathlib artifacts used by the MVP.

```sh
cd proof-lean
lake exe cache get Mathlib.Data.Real.Basic Mathlib.Tactic.Linarith Mathlib.Tactic.NormNum
lake build
cd ..
cargo build --workspace --locked
export PATH="$PWD/target/debug:$PATH"
export RIFT_PROOF_PROJECT="$PWD/proof-lean"
rift proof check
```

The verifier trusts the local Lean installation and the pinned Mathlib build/cache. Keep those under your control. Agent tools see only read-only mounts for the Lean toolchain, trusted imports and protected task files. The independent verifier uses separate Bubblewrap processes with network access disabled. The first process elaborates the candidate and exports the proof expression with the transitive auxiliary declarations it references. The second process loads the protected target in a fresh environment, independently computes dependency order, and kernel-checks every declaration and the proof against the protected goal. It consumes a bounded data package. It accepts candidate-local theorems and safe definitions. Other candidate-local declaration kinds return an explicit diagnostic. The final transitive axiom allowlist is `propext`, `Classical.choice` and `Quot.sound`. The verifier rejects external native computation and proofs that depend on `sorryAx`. [Workstream A validation](../benchmarks/proof-phase3-a/README.md)

## Solve

```sh
rift solve examples/first.mps --no-tui --format jsonl --proof-mode shadow
rift solve model.mps.gz --no-tui --proof-mode strict --proof-task-seconds 300 --proof-cpus 1
```

| Mode | Adaptive claim policy |
| --- | --- |
| `off` | Default. Starts no Proof session and requires no Lean installation. |
| `shadow` | Uses the existing numerical claim policy. Archives separate Lean verdicts and retains `agent_reported` trust for Adaptive bounds. |
| `strict` | A supported Adaptive bound initially receives `proof_status: "pending"` and `accepted: false`. A matching `verified` verdict can promote it to `lean_verified`. Adaptive infeasibility and unboundedness claims are rejected. |

`rift report bound` exits successfully when a strict claim enters the proof workflow. Its `accepted` field reports whether the bound is already eligible for aggregation. Both modes allow the original Baseline rules to end a solve independently. The Controller waits for pending work when both lanes have exited and exhaustion is the remaining outcome. A final solve decision, retraction, global deadline or user cancellation can cancel queued or active tasks. A stronger verified bound takes precedence while older accepted bounds remain available if the stronger claim is retracted.

Optional settings in the RIFT TOML file are shown below. Each task's deadline includes queue time, target generation, the Codex turn and independent verification. The CPU limit uses Linux process affinity or cgroups where available. Lean verification uses one Lean thread.

```toml
[proof]
mode = "strict"
task_seconds = 300
cpus = 1
queue_capacity = 4
project = "/path/to/RIFT/proof-lean"
effort = "high"
```

Set `model` in `[proof]` to select the Proof Codex model. `--proof-mode`, `--proof-task-seconds`, `--proof-cpus` and `--proof-project` override the corresponding solve settings. For standalone `rift proof` commands, `--proof-project` overrides the project path. If no project is configured, RIFT reads `RIFT_PROOF_PROJECT` and then looks for `proof-lean` in the current directory.

## Exact model and result semantics

`exact_mps` uses the Checker's GMP representation of the original MPS or MPS.GZ, including supported linear rows, ranges, integer markers, variable bounds, objective offsets and direction. It generates rational coefficients, with `null` for an absent finite lower or upper bound. Unsupported exact syntax or ambiguous data vectors yield `unknown` with an explicit diagnostic. For a maximization claim RIFT negates the original objective and reported bound to use the same lower-bound rule. The reported bound is interpreted as the exact dyadic rational represented by the report protocol's finite `f64`. Original model coefficients never use that conversion.

The Lean theorem quantifies over real assignments and requires an integer witness for every integer variable. The counterexample theorem requires an exactly feasible assignment with a strictly smaller normalized objective. A failed tactic, rejected candidate, timeout or abandoned turn yields no counterexample.

An effective `lean_verified` dual can coexist with a tolerance-checked `miplib_verified` incumbent. Their exact gap is reported as unknown. A numerical Baseline bound can still support a Baseline gap or optimality decision, with its claim IDs in `termination.supporting_claims`. Strict mode provides formal verification of individual Adaptive finite dual claims.

## Inspect and replay

Within `runs/<session_id>/`, `events.jsonl` records Adaptive `claim_received`, the `create_proof_task` effect, `proof_agent_started`, `proof_candidate_archived`, `proof_finished` and the applied `proof_status_changed` and `claim_changed` effects. A raw proof verdict and its applied status can differ when it arrives after a retraction or deadline. Use the applied effect and final `result.json` to audit Controller decisions.

```text
proof/
  prompt.md
  transcript.jsonl
  stderr.log
  tasks/<task_id>/
    request.json
    task.json
    exact-model.json
    RIFTTarget.lean
    Candidate.lean
    result.json
  work/<task_id>/
```

The transcript records the Proof Agent's evidence and workspace reads when it executes them. The protected task archive records the original model and evidence hashes, target and candidate hashes, verification time and outcome. Source and result files appear as their stages complete. A task that never enters the queue can be audited from the journal. `Candidate.lean` consists of a `-- verified` or `-- disproved` header and one Lean proof term, commonly a `by` block. Use `have` inside the term for auxiliary lemmas.

```sh
# Replay a finite Adaptive bound from a historical session, including a proof-off session.
rift proof replay /path/to/runs/session-id --claim-id 12 --output ./replay-12

# Start a new independent Agent turn from an already archived task.
rift proof run-task /path/to/task.json --output ./replay-task

# Verify an archived candidate without contacting Codex.
rift proof verify /path/to/task.json /path/to/Candidate.lean

# Certify an exact primal assignment against the full original model.
rift proof witness /path/to/task.json /path/to/Witness.json --output ./witness-result

# Verify a Lean proof through a singleton-objective column slice.
rift proof compact /path/to/task.json --candidate /path/to/Candidate.lean --output ./slice-result

# Export a protected target for a deterministic test without starting any Agent.
rift proof prepare examples/first.mps --bound 4 --output ./prepared-example

# Create an independent task with your own evidence and Adaptive inputs.
rift proof run examples/first.mps --bound 4 \
  --adaptive-workspace /path/to/adaptive/workspace \
  --adaptive-transcript /path/to/adaptive/transcript.jsonl \
  --evidence /path/to/evidence.md --output ./proof-example
```

`--output` creates a new directory under an existing parent. Paths in `task.json` are absolute. If you move a session, use `proof replay` on the new session path to regenerate a task from its relative archival layout. Use `rift proof --task-seconds N` to override the standalone task deadline. Standalone proof exit codes are `0` on successful preparation or verification, `1` disproved, `2` proof engineering error, `3` unknown and `130` cancelled. CLI preflight and usage failures can also return nonzero.

`Witness.json` carries `task_id`, `model_hash`, `target_hash`, a canonical `objective` string, and one rational string in `values` per original column. The default witness command requires a strict counterexample. With `--feasible-only`, Lean can certify the exact objective of a feasible witness and the command reports `feasible`. Proof Agent tasks may still submit a free Lean term, or choose a witness for disproof where offered. [Exact-witness validation](../benchmarks/proof-phase3-c1/REPORT.md)

The compact command reuses protected data for the full model and verifies the original bound. Its current slice supports exactly one nonzero objective column, retaining that column's original index and bounds and the entire objective. Omit `--candidate` to run the Proof Agent with historical task evidence. Use `--prepare-only --warm-bound VALUE` to compare two Claim compilations on the same in-process model without attempting a proof. [Compact-target validation](../benchmarks/proof-phase3-b/REPORT.md)

Reproduce a compact or witness experiment from its original archived task and frozen model. The run records the original and derived target hashes, the submitted candidate or witness, and the result. If a Wire V2 package passes the structural checks and enters independent replay, the task directory retains `proof-wire-v2.json`. A successful replay also leaves `kernel-receipt.json` with its polarity and audited axioms.

### Exercise the full solve on the sample

On `examples/first.mps`, native HiGHS normally finishes before the first Adaptive turn. To give both Codex sessions time on this small test, use a wrapper that immediately forwards worker probes, delays solver startup, then runs the original HiGHS worker. Point `RIFT_NATIVE_HIGHS_WORKER` to the native executable built or installed for this RIFT version.

```sh
export RIFT_NATIVE_HIGHS_WORKER="$PWD/target/debug/rift-worker-highs"
rift_probe_worker_dir=$(mktemp -d)
cat > "$rift_probe_worker_dir/rift-worker-highs" <<'SH'
#!/bin/sh
for arg in "$@"; do
  if [ "$arg" = --probe ]; then
    exec "$RIFT_NATIVE_HIGHS_WORKER" "$@"
  fi
done
sleep 180
exec "$RIFT_NATIVE_HIGHS_WORKER" "$@"
SH
chmod 700 "$rift_probe_worker_dir/rift-worker-highs"
RIFT_WORKER_DIR="$rift_probe_worker_dir" rift solve examples/first.mps \
  --no-tui --no-observer --threads 2 --time-limit 240 \
  --proof-mode strict --proof-task-seconds 180 --format jsonl
```

Look up the emitted session ID under the RIFT data directory and check `events.jsonl` for the finite Adaptive claim, Lean verdict and termination. Codex turn durations vary by run.

## Tests and troubleshooting

```sh
cargo test --workspace --all-features --locked
RIFT_TEST_LEAN_PROJECT="$PWD/proof-lean" cargo test -p rift --bin rift proof::verifier -- --include-ignored
RIFT_TEST_PROOF_PROJECT="$PWD/proof-lean" cargo test -p rift --features test-fixtures --test runtime strict_proof_survives_adaptive_exit_and_updates_the_bound -- --ignored
```

The tests cover exact export, asynchronous strict and shadow policy, retraction and late results. The Lean-dependent integration tests exercise proof replay, check rejected proof terms, and exercise actual verification from mock Codex and Worker events. To exercise real inference, run `rift proof run` or `rift proof replay` after signing in, then inspect the Proof transcript and verdict.

| Symptom | Check |
| --- | --- |
| `unexpected Lean revision` or a missing `.olean` | Use the project toolchain, fetch the pinned Mathlib cache and run `lake build`. |
| Checker rejects `--exact-model` | Build and use the Checker from this RIFT revision. Check `RIFT_SOLCHECKER_PATH` for an older binary. |
| Sandbox or namespace launch fails | Run in a Linux distribution with working Bubblewrap user and PID namespaces. Inspect `proof/stderr.log` and `events.jsonl`. |
| `AUTH_REQUIRED` | Run `rift login` using the same `RIFT_DATA_DIR`. |
| No proof task for the example | A quick Baseline solve can finish before Adaptive submits a bound. A standalone task or historical replay exercises proof generation independently of Baseline timing. |
| `unknown` | Read the task result for timeout, unsupported MPS, missing candidate or Lean rejection. |

## Implementation plan

1. Build and test the original commit on a supported Linux host before validating the changes. Reuse the existing mock Codex server, mock worker and Controller tests.
2. Add the pinned `proof-lean/` project and an independent verifier. Keep target construction and the allowed axioms under Controller control. Test both theorem polarities and rejection of untrusted proofs.
3. Add a persistent Proof Codex session in `crates/rift/src/agent/proof.rs`. Reuse the App Server protocol and Observer's read-only access pattern. Enforce read and write boundaries at process launch.
4. Export the original model from the GMP Checker. In `crates/rift/src/proof`, turn that export and a canonical claim into a protected Lean target and an auditable task record.
5. Use Controller effects from `rift-core/src/controller` to queue proof jobs in `rift/src/runtime`. In shadow mode, retain numerical claim policy. In strict mode, gate Adaptive dual aggregation on a matching verified result, honor retractions and deadlines, and keep Baseline termination independent.
6. Add configuration, dependency checks and replay commands. Test the asynchronous path with mocks, then exercise an actual Adaptive and Proof Codex session on a supported host.
