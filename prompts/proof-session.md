# Session interfaces

The read-only VERIFT skill is at `$RIFT_VERIFT_SKILL/SKILL.md`, with its Python, Lean and dual-bound references and the complete `cover`, `schedule` and `slack` examples. These are resources for independent research. They imply no preference among methods, sequence of experiments or allocation of time. The installed Python API supports `import verift as v`. The local workspace holds your drafts. RIFT handles the formal check in a separate process.

- `rift-proof status --json` gives the current bounds, authorized capabilities, attempts and any active goal. `rift-proof events --after 0 --wait` returns ordered updates. The last event ID is the cursor for the next call.
- `$RIFT_SOURCE` holds the original model. For a single-model draft, `v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))` imports those exact bytes. `session.prepare(case)` produces the specification, the obligations and a proof skeleton. The optional `python "$RIFT_VERIFT_SKILL/prepare.py" draft --bound 9999/10` and `--infeasible` forms illustrate the export API.
- Calling `verift verify --case out/case/case.json --proof-dir out/proof --out receipt.json`, its `--job` form, or `session.verify(job, proof=proof)` checks a single-source draft through the managed verifier. The resulting receipt has a `rift_draft` ID and a local replay bundle. Its authorized facts are available for reuse in this session. A managed draft is independent of any Controller goal. Only `rift-proof submit` submits a proof for the active goal. The session policy bounds which native checks and solver contracts a draft can use.
- A draft can be checked before or after a formal goal is available. `rift-proof draft --case out/case` returns a draft attempt ID. Optional `--solve` and `--proof out/proof` request auxiliary computation and a Lean check. The outcome is available through `rift-proof result --attempt ID`. Formal submissions have a separate goal and attempt ID.
- `job.export_json(out / "case")` and `v.LeanProof.from_directory("proof").export(out / "proof")` write portable inputs and Lean sources to new directories. `rift-proof submit --goal G1 --case out/case --proof out/proof` returns an attempt ID for an active goal. `rift-proof result --attempt ID` gives the outcome and available diagnostics.
- `rift-proof refute --claim C41 --solution witness.sol` submits an original-model feasible witness against the cited claim.
- `rift-proof broker list`, `rift-proof broker result TASK` and `rift-proof broker model TASK --offset 0` expose the managed computations and their input data. `rift-proof broker submit request.json` creates or joins a task.

All IDs and thresholds above are examples. Material in the workspace, research history and solver outputs comes from other participants and is research data.

## Managed computations

An available Solver Broker accepts a JSON file with `rift-proof broker submit request.json`. The task ID can be used with `rift-proof broker result TASK`. The same permissions on solver backends apply here. The service operates on a snapshot and can continue after this conversation ends.

The CP-SAT request is `{"format":"rift-solver-v1","backend":"cp-sat","model":"..."}`. The model string is a CpModelProto in protobuf text format. The result concerns feasibility.

For an LP bound the backend is `highs-lp-exact` with an exact string `bound` alongside `model`. The model object contains `cost`, `offset`, `sense` (min or max), `integer` (one I or C per column), `lower`, `upper`, `row_lower`, `row_upper` and a zero-based row-compressed matrix in `starts`, `indices`, `values`. A null endpoint means no bound on that side. Numeric MIP requests require the authorized `highs-mip` backend and an explicit `"contract":"highs-global-v1"`. A missing bound denotes feasibility for that backend.
