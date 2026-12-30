# RIFT protocol v3 and result schemas v3 and v4

The [report header](report-v3.json) stays at version 3. Check `schema_version` before reading a result or its session manifest. Two-lane runs still write [result v3](result-v3.json). Adaptive-only runs write [result v4](result-v4.json), including comparison runs with `--no-verify`. Both schemas are self-contained.

For v4, `baseline.status` is `disabled` and the backend, bounds and native exit are null. The manifest records `controller.no_baseline = true` and a null `baseline`. Do not map disabled to cancelled. Upgrade a v3-only reader to recognize v4 before enabling `--no-baseline`.

The [batch reader](../examples/read-results.py) accepts both result versions. For older v3 results, treat missing optional fields as unknown. A present `manifest.json` ties a result to its recorded settings. Its optional `started_at_unix_ms` gives the start time in UTC. An older run without a timestamp is listed by result modification time. These manifest fields do not change the worker/report protocol.

A report starts with a four-byte big-endian JSON length, followed by the header
and exactly the declared number of artifact bytes.

- A candidate uses MIPLIB SOL. Start with `=obj=` and the objective, then write one variable and value per line. Omitted assignments are zero.
- Dual bounds, infeasibility and unboundedness carry only a header and remain provisional for Adaptive by default. With --no-verify, inspect termination.trust for unverified decisions.
- `solve_model` is used by the Lean adapters. The header supplies `backend`, `options`, a structured Lean application in `model` and `archive_bytes` followed by the imported custom modules in the same format as `proof_finish`. The host checks the frozen application and generates the solver input. Acknowledgment returns the host job ID. The host publishes the result separately. A solve does not change reported bounds.
- `model_bind` sends `module`, `declaration` and `source_bytes`. The artifact is UTF-8 JSON Lines with one `[module_name, source]` per line. The immediate response gives a `binding_revision` when queued. Read `binding` from `status` for the latest outcome. The revision, content hash and declaration refer to the submitted snapshot.
- `proof_finish` sends `goal_id`, `binding_revision` and `archive_bytes`. The CLI reads the current goal and passed `baseModel` revision from the controller. It freezes the supplied directory into a stream of records, sorted by relative path. Each record starts with a little-endian 16-bit path length and 64-bit file size, followed by the UTF-8 relative path and file contents. The stream contains up to 3072 regular `.olean`, `.olean.private` and `.olean.server` files and at most 512 MiB. A receipt acknowledges submission.
- `proof` describes the active goal, attempts, snapshot hash, timings, dependency audit and verdict. `proof_finished_ms` is set only for a current goal accepted by Lean Replay. `lean_replayed` requires the revision and `base_model_hash` in `proof.replay` to match the latest passed binding. Inspect `proof.replay.solver_premise_count` and `solver_dependencies` for solver dependence. Read [result semantics](../docs/result-semantics.md) for the trust boundary.

The release also contains the Codex App Server protocol schemas used by RIFT.
Regenerate them with `bash scripts/generate-codex-schemas.sh schemas/codex`
and the pinned Codex CLI 0.180.0. The upstream attribution is included at
`third-party-licenses/Codex-NOTICE.txt`.
