# Changelog

## [Unreleased]

## [0.3.0]

- Give the Adaptive agent a complete Mathlib environment and a single proof goal when the gap closes.
- Submit proofs directly to the Controller and reuse verified Native computations and solver facts within the session.
- Support helper theorems, mutual recursion, and managed Mathlib imports in audited Native code.
- Provide Adaptive instructions in Chinese.

## [0.1.0]

- Run a native optimization solver and a Codex session in parallel for LP and MILP models in MPS format.
- Verify candidate solutions with the MIPLIB Checker and report the provenance of bounds and termination decisions.
- Inspect live progress in the terminal or consume JSON and JSON Lines in batch runs.
- Use HiGHS as the default backend, install SCIP on demand, or connect to a locally licensed Gurobi or COPT installation.
- Build release archives for macOS arm64 and Ubuntu x86-64 with pinned dependencies, an example model, and third-party notices.
- Read the experimental protocol and reproduce the cumulative benchmark plot from the aggregate data.
