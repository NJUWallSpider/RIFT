# Verification in RIFT v0.2.0

## Choosing a decision

Baseline, Adaptive and Proof can start together. Adaptive can post an explanation with `rift report method note.md` and stop with `rift finish`. Acknowledged materials and managed jobs remain available. A private channel provides Proof with ordered events and access to read-only research material.

An Adaptive bound can trigger a mathematical goal. For a current minimization incumbent P and relative tolerance ε, the fixed threshold is P − ε |P|. For maximization it is P + ε |P|. RIFT records the anchor solution and exact threshold. A better incumbent does not move the request. RIFT recomputes the final gap with the best accepted solution, including for ε greater than one. A refutation requires a strict original-model witness. A witness that also disproves the active goal retires its ID. A later goal receives a fresh ID.

Certification of infeasibility needs no incumbent. Native success takes priority when both paths suffice and all admitted contradictions have been resolved. [Result fields and replay](result-semantics.md)

## Authoring and reuse

Proof starts with an independent mathematical brief, a persistent Goal and the pinned VERIFT skill, including its three examples and reference manuals. Its prompt records the source path, gap, capabilities and read-only history. No proof strategy or time allocation is prescribed.

| Operation in the session | Semantics |
| --- | --- |
| `rift-proof events --after 0 --wait` | Read ordered updates, including repeated bounds, attempts and invalidations. |
| `rift-proof status --json` | Inspect progress and any current mathematical request. |
| `rift-proof draft --case out/case --solve` | Prepare an independent draft and resolve authorized facts. Optional `--proof out/proof` checks Lean. |
| `verift verify --case out/case/case.json --proof-dir out/proof --out receipt.json` | Ask the controlled worker to verify a single-source draft. Sealed `--job` and Python `session.verify` use the same route. |
| `rift-proof submit --goal G1 --case out/case --proof out/proof` | Freeze an attempt against the actual active request. Inspect it with `rift-proof result --attempt ID`. |
| `rift-proof refute --claim C41 --solution witness.sol` | Supply an original-space counterexample for independent checking. |
| `rift broker submit request.json` or `rift-proof broker submit request.json` | Start or join an allowed solver task. The task ID identifies a snapshot. VERIFT determines mathematical reuse. |

The Proof sandbox has a local draft directory for preparing and inspecting jobs. With the managed runtime, both CLI and Python verification transport the frozen inputs and Lean sources through the Proof channel. The host independently pins the original file, import profile and permitted builds. Caller restrictions can narrow the policy. The projected receipt includes `rift_draft` and the client reconstructs a portable bundle. Managed drafts have no authority over the session outcome. Ordinary log text, local solver objects and agent-authored receipts cannot populate the host cache.

The formal worker checks an accepted submission against the current session, model, frozen goal and policy. It may reuse an identical checked theorem or compatible authenticated solver facts. Changing the proof forces a fresh theorem check. Empty-state review disables all reuse. Issuer keys and the private cache stay outside the agent workspaces and review package.

## Shared solver installation

`dependencies.json` supplies the native HiGHS archive and the highspy and OR-Tools wheels. The VERIFT build reads these pins directly. The controller checks solver and adapter identities, the locked files and the selected Baseline library. HiGHS is loaded from RIFT’s official shared library. OR-Tools keeps its wheel’s private dependencies for ABI compatibility. Its internal HiGHS dependency is never selected as the VERIFT HiGHS backend. The exact LP path checks row multipliers over rational data. A numeric MIP oracle needs explicit permission.

~~~sh
rift setup
rift doctor
rift solver-env
export RIFT_VERIFT_HOME="$(rift solver-env --home)"
export VERIFT_RIFT_LOCK="$RIFT_VERIFT_HOME/dependencies.json"
~~~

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
