# Verification in RIFT v0.2.0

## Choosing a decision

Baseline, Adaptive and Proof can start together. Adaptive can post an explanation with `rift report method note.md` and stop with `rift finish`. Acknowledged materials and managed jobs remain available. A private channel provides Proof with ordered events and access to read-only research material.

Proof can submit an original-model bound or infeasibility claim at any time. The host reads the claim from the frozen case, assigns the submission its own goal ID and verifies it under the session policy. An independent submission does not replace a pending named goal. The Controller keeps the strongest verified bound, even if a feasible point arrives later. A sufficient certificate closes the run after outstanding candidate checks and conflict review. Active Proof work can continue after both solvers exit.

An Adaptive bound can also trigger a named mathematical goal. For a current minimization incumbent P and relative tolerance ε, the fixed threshold is P − ε |P|. For maximization it is P + ε |P|. RIFT records the anchor solution and exact threshold. A better incumbent does not move the request. RIFT recomputes the final gap with the best accepted solution, including for ε greater than one. A refutation requires a strict original-model witness. A witness that also disproves the active goal retires its ID. A later goal receives a fresh ID.

Certification of infeasibility needs no incumbent. Native success takes priority when both paths suffice and all admitted contradictions have been resolved. [Result fields and replay](result-semantics.md)

## Authoring and reuse

Baseline dual bounds stay in the event journal. They never interrupt Proof. The controller can end the solve directly when the verified incumbent and the Baseline bound meet the configured tolerance and outstanding conflicts have been resolved. Routine Adaptive updates are grouped at least 30 seconds apart. Goal publication, invalidation and verification results bypass this interval.

For standalone Lean experiments, `rift doctor` reports whether the top-level Mathlib module is installed. Fresh managed installs fetch the pinned Mathlib cache (several GB unpacked). A prebuilt package directory may contain only the modules used by VERIFT. If a new VERIFT import is missing, setup builds it offline from the pinned local dependencies in a private copy and leaves the supplied cache intact.

Inside Proof, a plain `lean Test.lean` on a file without a module header uses the common VERIFT plan imports (`Verift`, `Verift.Claim`, `Verift.View`, `Verift.Fact`, `Verift.Bounds`). The prepare callback selects the scheduling and native imports from the latest matching job's generated header. With warmup disabled the defaults stay at the common imports. Full Mathlib is available by explicit import on installations that include it. The scratch `leanc` driver links a read-only static archive built from the same pinned `Verift.Native` source. Formal verification rebuilds its own executable in isolation.

`rift setup` saves a read-only Lean header snapshot for each import combination. Without a snapshot Lean loads the same modules on demand. Explicit imports, `prelude`, `module` and additional CLI flags retain normal Lean behavior. Scratch checks do not include job data or generated definitions. Use `session.check_lean(job, proof=...)` to check the actual proof against its own `Generated.*` modules, especially when working with several jobs at once.

Proof starts with an independent mathematical brief, a persistent Goal and the pinned VERIFT skill, with on-demand examples and reference manuals. Its prompt records the source path, gap, capabilities and read-only history. No proof strategy or time allocation is prescribed.

| Operation in the session | Semantics |
| --- | --- |
| `rift-proof events --after 0 --wait` | Read ordered updates, including repeated bounds, attempts and invalidations. |
| `rift-proof status --json` | Inspect progress and any current mathematical request. |
| `job = session.prepare(case)` | Prepare the original specification and obligations in the Proof sandbox. |
| `session.prefetch(job, facts=[ref])` | Resolve selected premises on the host while writing the proof. Omit `facts` for all slots. No Lean file or claim receipt is involved. |
| `session.check_lean(job, proof=proof)` | Get a Lean editor report from the host. A successful check carries no proof authority. |
| `session.verify(job, proof=proof)`, `session.verify_async(...)`, `case.verify(...)` or `verift verify` | Start formal verification. On acceptance the host immediately notifies the Controller. |
| `task.progress()` and `task.attempt_id` | After admission use `task.pause()`, `task.resume()`, or `task.cancel()`. Await the result with `await task` or `task.result()`. |
| `rift-proof status --json` and `rift-proof result --attempt ID` | Inspect the active attempts, phase and elapsed time. Use `pause`, `resume` or `cancel` in place of `result` to control an attempt. |
| `rift-proof refute --claim C41 --solution witness.sol` | Supply an original-space counterexample for independent checking. |
| `rift broker submit request.json` or `rift-proof broker submit request.json` | Start or join an allowed solver task. The task ID identifies a snapshot. VERIFT determines mathematical reuse. |

The Proof sandbox prepares a single-source job locally. The synchronous and asynchronous VERIFT calls transport only frozen case files and Lean sources through the Proof channel. Lean checks use a fresh private editor for each call. Inspect `check.checked` and `check.log_tail` for diagnostics. These checks do not resolve solver obligations or publish theorems. Full verification can reuse authorized facts. The host independently pins the original file, import profile and permitted builds. Caller restrictions can narrow the policy. The projected verification receipt includes `rift_attempt`. Only the original private receipt and bundle go to the Controller. A verified partial bound remains available while the solve continues. No second verification or separate submission is required.

Pausing suspends a live worker in place. Wall-clock budgets continue. Cancellation is terminal for that attempt. A client that disconnects stops renewing its lease. To retry, call verify again. Progress includes Lean compilation, kernel comparison, native compilation and execution. Each native computation module imports Verift.Native. The trusted worker builds all its audited gates together with `leanc -O3` and executes the result in a separate sandbox. Ordinary log text, local solver objects and agent-authored receipts cannot populate the host cache.

After checking inputs and policy, VERIFT can run the Lean check and native decisions concurrently in separate sandboxes. They share a deadline and a process-tree memory budget. A failed branch stops its peer. The Controller requires a complete accepted receipt. Local Lean compilation alone can prove a conditional theorem without evaluating either premise. Observer and the TUI show both branches and total elapsed time. In a receipt, `metrics.checks_us` measures wall time for this pair. The separate `proof_us` and `native_us` can overlap.

For fixed instance data, use `case.bind(..., specialize=True)`. A native computation can read `Generated.Parameters.values_c.toArray` directly. The proof sees the same row-major list as `Data.values_c`. VERIFT derives the binary blocks from checked parameters, seals them with the generated module and rebuilds them from inputs on replay. With reuse enabled, changing the target bound can reuse the compiled data module while requiring a new goal. Parameter loading alone requires no native decision.

When reuse is enabled, the host preloads the Lean library in parallel with Proof. After `session.prepare(case)` freezes a matching single-source case, the host can also compile its generated goal and obligations. A newer distinct case supersedes a speculative build, while repeated requests for the same case share it. Cancelling the last verification of a case also stops its pending warmup. The bounded queue accepts case inputs only. It never compiles agent proofs or helper code during warmup. `check_lean()`, `verify()` and the Controller can use completed artifacts from the same run. A verifier joins a matching build for at most one third of its remaining budget, capped at 60 seconds. If no result is available it builds the goal itself. Only the trusted challenge project supplies modules for the isolated solution build. Draft files and solution build outputs never enter this cache. Replay starts from a clean state and can reuse its own trusted modules within that attempt. See `proof-warmup.jsonl` for the background timings and `reuse` in each report for the level used. A `goal` hit still requires a proof check.

The Controller compares each independent request with the verified incumbent before and during verification. A conflicting request stops with `INCUMBENT_CONFLICT`. The same crossing tolerance applies as in final adjudication. A floating incumbent alone cannot refute a claim. Observer receives the exact comparison with the current gap requirement and the named goal, and a bounded public Lean diagnostic on a failed draft. Only an accepted receipt can establish a proof.

The formal worker checks an accepted submission against the current session, model, frozen claim and policy. It may reuse an identical checked theorem or compatible authenticated solver facts. If verification of the same frozen case and proof is already running, the host waits for the supervisor to publish its result before the next reuse-enabled check. Each request still checks its own policy and target and receives its own receipt. Changing the proof forces a fresh theorem check. Empty-state review disables all reuse. Issuer keys and the private cache stay outside the agent workspaces and review package.

## Reusing CP-SAT work

With an installed worker and permission to use CP-SAT, Adaptive and Proof link the same checked OR-Tools wheel directories into their private environments. The sandbox grants read access to those wheel directories. On macOS, `cp_model` also loads NumPy and pandas extensions. RIFT links only individual binaries that match the corresponding locked session files byte for byte. Each environment retains its own broker hook. A single isolated host import starts during model preparation and can overlap both agents and Lean warmup. It has a 90-second limit and never gates a solve. See `ortools-warmup.json` for the outcome and duration when it finishes. The import does not solve a model or create a certified fact.

When both CP-SAT and the managed worker are available, RIFT installs an adapter in each authorized agent's per-run Python environment. Proof can also reuse its own direct searches. Adaptive can list only its own requests. Ordinary OR-Tools `CpSolver.solve` and `Solve` support feasibility searches with bounded integer rows, Boolean guards and clauses, optional intervals, NoOverlap, NoOverlap2D, Cumulative and AllDifferent. The host caps worker count and accepts explicit seeds, time limits, randomized search, `stop_after_first_solution`, `cp_model_presolve` and the 2D timetable, energetic, area energetic and `use_try_edge_reasoning_in_no_overlap_2d` options. The broker preserves an explicit `use_area_energetic_reasoning_in_no_overlap_2d` value. If this search returns UNKNOWN, a diagnostic suggests trying the default. A plain feasibility model and the empty objective from `minimize(0)` share the same problem identity. Native responses supply status, values and statistics. For `log_search_progress`, the host captures search logs in the solver response and the client delivers them at completion according to `log_to_stdout` and `log_to_response`. Logs are excluded from certified facts. A cached infeasibility result has no new search statistics. Callbacks, nonzero objectives, unsupported parameters and other model families keep local behavior. The adapter prints a short fallback reason to stderr once per reason (up to 16 notices per process). `solver.rift_fallback_reason` records it for each call. `solver.rift_task_id` identifies the request, and `solver.rift_fact_ids` lists its authenticated facts. A feasible witness, UNKNOWN, and a local solver response cannot certify infeasibility.

Proof can read the snapshot as data through `rift_broker.cp_model(task_id)`. The helper uses `rift-proof broker model TASK --full` to assemble bounded IPC frames. No Python code from Adaptive is evaluated. For example, after checking the available capabilities and choosing the original-direction bound, a proof session can do the following.

```python
import rift_broker
import verift as v

case = v.Case.dual_bound(source, bound)
refs = [case.infeasible(rift_broker.cp_model(task), solver="cp-sat", name=f"box{i}")
        for i, task in enumerate(task_ids)]
policy = v.TrustPolicy(solvers=[v.CpSat(), v.CpSatGlobal()])
with v.Session(policy=policy, expected_inputs=v.ExpectedInputs(source),
               expected_claim=v.Claim.dual_bound(bound)) as session:
    job = session.prepare(case)
    facts = session.prefetch(job, facts=refs, reuse="only").result()
    print(facts.summary(), facts.fact_refs)
```

The affine contract remains `integer-linear-v1`. The separate `cp-sat-global-v1` contract pins the variable domains, constraint order, guards, interval references, dimensions and resource loads. A solver build and trust domain must match. A cache miss can be followed by an ordinary prefetch if solving is authorized. Only an applicable authenticated result becomes a premise. A Lean proof must still cover all original counterexamples, including rounding and symmetry arguments. Closed native computations such as enumeration require separate `native=True` authorization. The installed skill's `packing` example includes a complete reduction and proof.

The ignored regression `real_codex_snowy_broker_reuse` takes `RIFT_TEST_SNOWY_MPS` pointing to the original neos-4338804-snowy MPS gzip file. It checks seven infeasible layouts in the real agent sandboxes, compares fact IDs under cache-only prefetch, and validates a new 1471 placement against every original row. This regression exercises the interface without a remote model call.

## Shared solver installation

`dependencies.json` supplies the native HiGHS archive and the highspy and OR-Tools wheels. The VERIFT build reads these pins directly. The controller checks solver and adapter identities, the locked files and the selected Baseline library. HiGHS is loaded from RIFT’s official shared library. OR-Tools keeps its wheel’s private dependencies for ABI compatibility. Its internal HiGHS dependency is never selected as the VERIFT HiGHS backend. The exact LP path checks row multipliers over rational data. A numeric MIP oracle needs explicit permission.

With `[verification].highs_numeric = true`, VERIFT first tries to encode the MIP exactly by scaling. If that fails, it can round coefficients to binary64, widen constraints to retain every original feasible point, and correct the normalized objective bound using exact rational arithmetic. The solver fact then records `numeric_encoding.mode = "outward-binary64-v1"` and `numeric_encoding.objective_correction`. This remains a solver-trusted result. A missing finite error bound or unsupported matrix magnitude can still prevent encoding.

~~~sh
rift setup
rift doctor
rift solver-env
export RIFT_VERIFT_HOME="$(rift solver-env --home)"
export VERIFT_RIFT_LOCK="$RIFT_VERIFT_HOME/dependencies.json"
~~~

The standalone verifier can locate Lean, Mathlib, the two solver libraries and the Linux sandbox from `RIFT_VERIFT_HOME` alone. The lock variable is for building VERIFT. Use `"$RIFT_VERIFT_HOME/.venv/bin/python"` to author models with the same pinned Python wheels.

The JSON returned by `rift solver-env` includes the canonical executable and interpreter and a map of solver, Lean and sandbox paths. The managed environment is read-only for authors. Use the map to launch an external process with the same builds. A local VERIFT checkout can read the sibling RIFT lock when no explicit lock is set. The shared engine requires no separately maintained solver version list.

## Migration

Existing TOML settings work with the new defaults. Run setup for the new dependency digest. A source build uses the matching VERIFT checkout or the checksummed source subset included in a full release archive. The versioned configuration, verifier and writable state must stay under the operator’s control. Rebuild custom integrations against protocol 3. Historical v2 results retain their original provenance. [Configuration](configuration.md)

## Validation

Two V100 runs used the historical anonymized inputs, HiGHS 1.16.0, four threads per CPU group, a 0.0001 gap limit, a 1,200 second deadline, offline agent tools and no Observer. The machine provided CPU affinity without a writable delegated cgroup. Both runs used the independent Proof brief. They preceded the transparent CLI and Python cache integration, which was tested separately with controlled conversations and the real checker and verifier.

| Instance | Outcome | Decision time | Evidence |
| --- | --- | ---: | --- |
| 0124 | `gap_limit` | 0.170 s | Native HiGHS bound 69 and a checked solution |
| 0174 | `infeasible` | 361.359 s | KERNEL proof after the first submission failed |

For 0174, the goal was issued at 83.034 s, Adaptive finished at 88.522 s, and formal verification succeeded at 361.358 s. Cleanup finished at 361.518 s. The run reported 270,880 Adaptive tokens and 1,812,452 Proof tokens, including cached input. This is a functional check on two instances. The [paper’s historical benchmark](reproducibility.md) uses a different acceptance rule.

For the upstream host integration fixtures use the matching trusted VERIFT checkout and an empty output directory. The test checks 0174, 0004, 0030 and the exact HiGHS example. The 0030 threshold is a test value. A bound without a checked assignment does not demonstrate an end-to-end gap result.

~~~sh
export RIFT_VERIFT_HOME="$(rift solver-env --home)"
"$RIFT_VERIFT_HOME/.venv/bin/python" -I -B scripts/check-verification.py --rift "$(command -v rift)" --out tmp/checks --negative
cargo test --locked -p rift --all-features --test runtime accepted_work_survives_both_agents_and_replays -- --ignored
cargo build --locked -p rift --bin rift
cargo test --locked -p rift --bin rift real_codex_proof_skill_and_one_way_access -- --ignored
~~~
