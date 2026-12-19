# Changelog

## [Unreleased]

- Provide `RIFT.Goals` and `#check_rift_result` for agent-selected global bounds, infeasibility and unboundedness. Agent 1 can revise the goal and bound during a run.
- Report `optimal` when the relative gap meets the configured tolerance and preserve the measured gap.
- Add `python-sat` to Adaptive's offline Python environment. Use the `pysat` backend for Boolean SAT solving.

## [0.4.0]

- Upgrade HiGHS and highspy to 1.16.1. Send improving, verified Adaptive solutions to the live HiGHS MIP search by default. Use `--no-inject-solutions` to disable this.
- Replace the single Adaptive session with parallel solve and proof agents sharing one frozen model and a one-way workspace mirror.
- Provide Lean 4 and Mathlib and return exact MPS expansion feedback to Agent 2.
- Finalize on receipt of both `rift solve finish` and `rift proof finish`. Record both timestamps in the result.

## [0.1.0]

- Run a native optimization solver and a Codex session in parallel for LP and MILP models in MPS format.
- Verify candidate solutions with the MIPLIB Checker and report the provenance of bounds and termination decisions.
- Inspect live progress in the terminal or consume JSON and JSON Lines in batch runs.
- Use HiGHS as the default backend, install SCIP on demand, or connect to a locally licensed Gurobi or COPT installation.
- Build release archives for macOS arm64 and Ubuntu x86-64 with pinned dependencies, an example model, and third-party notices.
- Read the experimental protocol and reproduce the cumulative benchmark plot from the aggregate data.
