# Changelog

## [Unreleased]

## [0.2.0]

- A native Baseline decision or an accepted original-model VERIFT receipt is required for success. Adaptive reports remain visible as research progress.
- Run an independent Proof Agent with the pinned VERIFT skill. Continue accepted checks after either agent finishes. Store exact objective and threshold values, authenticated facts and proof dependencies.
- Use RIFT's HiGHS and OR-Tools builds for managed computation. Direct VERIFT CLI and Python verification in the Proof workspace can warm the same session's authorized cache.
- Observer follows Proof research, draft checks and formal attempts independently of Adaptive and records the verified conclusion when Proof closes a solve.
- Use `rift replay RUN --model ORIGINAL` for a full record or its smaller `review/` directory. Inspect the shared runtime with `rift solver-env`.
- Migrate readers to schema and protocol 3. Version 2 preserves historical `agent_reported` results. Old TOML settings remain valid. Re-run setup for the new dependency lock. The writable HiGHS source tree has been removed.

## [0.1.0]

- Run a native optimization solver and a Codex session in parallel for LP and MILP models in MPS format.
- Verify candidate solutions with the MIPLIB Checker and report the provenance of bounds and termination decisions.
- Inspect live progress in the terminal or consume JSON and JSON Lines in batch runs.
- Use HiGHS as the default backend, install SCIP on demand, or connect to a locally licensed Gurobi or COPT installation.
- Build release archives for macOS arm64 and Ubuntu x86-64 with pinned dependencies, an example model, and third-party notices.
- Read the experimental protocol and reproduce the cumulative benchmark plot from the aggregate data.
