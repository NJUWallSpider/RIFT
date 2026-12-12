# MIPLIB 2017 Solution Checker

The source files in this directory come from the [2026 Land-Doig MIP
Competition's repackaged MIPLIB Checker](https://www.mixedinteger.org/2026/competition/miplib2017-checker.zip),
with the objective offset fix announced on December 9, 2025.
The SHA-256 of that archive is
`025577624a9f5506d43003155a14a216b52e8ef397db40c3c9dd8d607b0092df`.
The Zuse Institute Berlin MIT license is in [LICENSE](LICENSE).

RIFT builds a separate `rift-solchecker` process with GMP and zlib. Its
entry point reports the checker-recomputed objective and maximum violations
as JSON. The same MPS reader exports metadata and the linear model for
native solver workers. A check exits with 0 for acceptance, 1 for a rejected
candidate, 2 for invalid SOL input, and 3 for a model or checker error.

`rift-solchecker --exact-model model.mps[.gz]` exports the linear model with
finite scalars encoded as GMP rational strings. Missing bounds use `null`.
Exit code 4 identifies unsupported input in exact export, including model
extensions and ambiguous RHS, RANGES, or BOUNDS vector selection.

The adapted reader handles inline objective headers, compact and fixed
cards, duplicate coefficients, and gzip input. Its model export preserves
column order and distinguishes missing bounds from numeric values. The SOL
reader rejects unknown or duplicate assignments. Fixed-format variable
names containing spaces use the MIPLIB underscore aliases in SOL files.
RIFT accepts linear LP and MILP models through this path.
