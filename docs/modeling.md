# Modeling in Lean

RIFT 0.5 uses ordinary Lean 4.36.0 functions and Mathlib. An executable `Model V` generates data for binding and solving. Its `denote` function gives a mathematical problem on functions `V → ℝ`. The same model can appear in Lean lemmas, solver calls and a binding receipt.

## Choose a workflow

Adaptive can explore directly with any authorized solver interface. Report improvements immediately and develop general arguments before a goal arrives. Use the Lean solver interfaces when a result will serve as a proof premise. A self-contained proof needs no solver calls.

The [Adaptive quick reference](../lean/agent/README.md) is staged read-only at `$RIFT_API/README.md` in each session. [BaseModel.lean](../lean/agent/BaseModel.lean), [Proof.lean](../lean/agent/Proof.lean) and [Solve.lean](../lean/agent/Solve.lean) form a runnable example. The proof file derives an unconditional lower bound. Compiling the examples alone never starts a solver.

## Build a model

Choose independently whether to parameterize the index space and the coefficients. Concrete values simplify direct computation, but unfolding large enumerations or tables can hit Lean’s recursion limit. Abstracting only the coefficients can still leave a large index enumeration to unfold. Parameters can reduce unfolding and make proofs reusable. Verify any hypotheses about the data when applying a general result to the instance.

Save the following as `BaseModel.lean` for [demand.mps](../examples/demand.mps). The concrete instance must be a top-level `def baseModel`. Bind this instance to the MPS as soon as it is ready. You can develop the proof while the check runs.

```lean
import RIFT

open RIFT

variable {I : Type}

def demand (s : IndexSpace I) : Family (NamedConstraint I) :=
  Family.on (.fin 1) fun _ => ⟨"DEMAND", .ge (Affine.sum s fun i => Affine.var i) 3⟩

def build (s : IndexSpace I) (c : I → Rat) (name : I → String) : Model I where
  index := s
  column i := ⟨name i, .integer (.finite 0) (.finite 3)⟩
  objective := ⟨.min, Affine.sum s fun i => c i * Affine.var i⟩
  groups := #[demand s]

-- Bind this instance of min X + 2Y, X + Y ≥ 3, X,Y ∈ {0,1,2,3}.
def price (i : Fin 2) : Rat := if i.val = 0 then 1 else 2
def colName (i : Fin 2) := if i.val = 0 then "X" else "Y"
def baseModel := build (.fin 2) price colName
```

This minimizes `X + 2Y` subject to `X + Y ≥ 3`. The two integer variables range from 0 through 3. The optimum is 3 at `(3, 0)`. In [first.mps](../examples/first.mps), X has upper bound 2 and Y is binary. The optimum there is 4 at `(2, 1)`. The library includes [a parameterized lower-bound proof](../lean/agent/Proof.lean) and [a proof of optimality](../lean/tests/First.lean).

Use `IndexSpace.fin`, `prod`, `sum`, `sigma` or `ofEquiv` for typed variable keys. `ofList` and `ofArray` take distinct keys and a proof of uniqueness, filled by `decide` for concrete lists. A `Family.on` builder generates one named constraint per index. Use `Affine.sum` over an index space, list or array to assemble sparse expressions. Use normal Lean functions to filter indices and compute coefficients. [Ranged.lean](../lean/agent/Ranged.lean) demonstrates separate input parameters, sparse keys, repeated terms, reversed column order, a ranged row and a maximization offset.

## Bind the original model

Inside a running Adaptive session, submit the source and poll the controller.

```sh
rift model bind --module BaseModel --decl baseModel
rift status --json
```

The initial `accepted` response means queued. Compare `binding_revision` with `binding.revision`. Submit a proof only after `binding.status` reaches `passed` for that revision. On failure, inspect `binding.detail`, correct the model and bind again. Replay compares the module that declares `baseModel`, its checked definition and all custom declarations it uses, including data in other modules. If any change, rebuild the affected modules and bind again. A new revision immediately invalidates a pending proof. Proof-only edits reuse the binding.

The CLI collects up to 1,024 Lean source files under the workspace, with a 256 MiB limit on the encoded archive. Use plain dotted identifiers and matching source paths such as `Data/Inputs.lean` for `Data.Inputs`. Hidden directories, `tmp`, symlinks and precompiled files are skipped. Encode parameters in the submitted Lean sources. The host rebuilds the transitive imports in isolation, then compiles the audited model definitions to native code. Both binding and managed solver calls require native compilation. A solver worker can reuse compiled definitions across parameter values in the same snapshot. A submitted `main` cannot replace the exporter. Keep the model executable and pure. For example, `IndexSpace.ofList keys (by native_decide)` can prove that sparse keys are distinct. Binding accepts the same native computation axioms as Replay and still checks their dependencies. The exporter rejects unsafe or partial dependencies, unapproved axioms, foreign implementations and opaque model dependencies.

Only linear models can bind to MPS. Preserve each ordinary row's direction and coefficients. Use `.ge` for `G`, `.le` for `L` and `.eq` for `E`. Multiplying a row by −1 or rescaling it changes the data checked by the binder.

The fixed projection uses exact rationals. It combines repeated coefficients, removes exact zeros, moves row constants to the right, represents binary columns as integers in [0, 1], and splits a proper range into `:lower` and `:upper` rows. Duplicate names and suffix collisions are errors. The host compares names, domains, every nonzero coefficient, right-hand sides, sense and offset with the GMP reader's output. Original names determine identity. Use the MPS metadata's SOL aliases only when writing a candidate.

The snapshot lives in `artifacts/model-sources/<hash>.jsonl`. Completed comparisons save details under `bindings/<revision>/`. The successful receipt's `variable_map[i]` is the zero-based position in the original column order of Lean column `i`. The receipt identifies the source and dependencies, declaration, toolchain, library and exact streams. The comparator makes the decision by comparing the actual data. An interrupted check can leave only the source archive and event history.

## Call a solver from Lean when needed

Save this as `Solve.lean` in the same workspace.

```lean
import BaseModel

open RIFT

def main : IO Unit := do
  let answer ← HiGHS.solve baseModel { timeLimitMs := 30000, threads := 1 }
  match answer with
  | .error e => throw (IO.userError (toString e))
  | .ok receipt =>
    IO.println (repr receipt.raw)
    IO.println (repr (receipt.raw.value? baseModel 0))
    IO.println receipt.evidenceId
```

```sh
lean -o BaseModel.olean BaseModel.lean
lean --run Solve.lean
```

Use `CPSAT.solve` for CP-SAT. The `highs` and `cp-sat` backend permissions apply. Import the compiled model module in the solve script. Pass the model name or a constructor call directly, including inside a loop, for example `HiGHS.solve (block l r) opts`. A helper that receives only an opaque runtime `Model` loses its origin. Pass the constructor arguments into the helper instead.

RIFT captures `Nat`, `Int`, `Rat`, `Bool`, `String`, `Fin` and options or pairs of those parameters by value. If a script parses `l` and `r` from command-line arguments, use the concrete values in the proof, for example `(block 0 9).denote`. Replay checks simple scalar reductions by kernel definitional equality. It does not run the parsing code. Keep structural inputs such as tables, index spaces and coefficient functions in the compiled model module. A changed model or data dependency requires a new solve even if the resulting solver input happens to be identical.

The host runs the pinned adapters within the shared Adaptive thread budget. Each completed session solve publishes the input, backend model, native result and `receipt.json` under the read-only `tools/solves/<requestId>/`. Standalone runs outside RIFT produce local diagnostics only. `raw.incumbent` follows the model's index order. `raw.objective` and `raw.bestBound` use the original objective direction. The rational representation of a floating-point answer captures the returned binary value. Its mathematical validity still depends on the solver and the numerical conversion.

| Backend | Supported input |
| --- | --- |
| HiGHS | LP and MILP with continuous, integer or binary variables and linear constraints. The adapter converts exact coefficients to binary64. |
| CP-SAT | Bounded integer or binary variables, finite unions of integer intervals, integer constraints, and integer or floating-point objectives. Boolean constraints, enforcement, all-different, element, table, intervals, scheduling, circuit and automaton are available through `Constraint`. |

See [Schedule.lean](../lean/agent/Schedule.lean) for an executable schedule. CP-SAT rejects real variables, unbounded domains and fractional constraints. The adapter does not apply automatic scaling. Native restrictions on combinations and expression sizes still apply. Use optional intervals to condition scheduling tasks. A zero-length task contributes no cumulative load but still participates in `noOverlap`.

## Prove and report

Every `Problem` is minimization-oriented. An upper bound `U` for a maximization problem is an `IsLowerBound` of `-U` after normalization. Restore the original sign and offset for `rift report bound`. Other goals include `IsInfeasible`, `IsUnboundedBelow` and `IsOptimal`. Use `family_holds_of_feasible` and `domain_holds_of_feasible` to recover individual hypotheses. For the fixed exporter, `flatten_correct` and `expand_mip_correct` prove that encoding and decoding assignments preserve feasibility and objective values. `expand_column` preserves each original column name and value.

A [`Relaxation P Q`](../lean/RIFT/Relation.lean) maps feasible points of `P` to feasible points of `Q` without increasing the objective. Given `h : Relaxation P Q`, use `h.transferLowerBound hb` or `h.transferInfeasible hi` to carry a lower bound or infeasibility from `Q` back to `P`. For the reverse direction, establish `Relaxation Q P`. [Proofs.lean](../lean/tests/Proofs.lean) shows both kinds of conclusions. You can also prove the connection directly.

Report candidates with `rift report solution candidate.sol`. Use `rift report bound --value VALUE`, `rift report infeasible` or `rift report unbounded` for mathematical claims. Retract a mistake with `rift report retract <claim_id>`. A report can trigger a new proof goal. Read the source as soon as you receive the goal. RIFT compiles it in the background. Once `proof.status` in `rift status --json` reaches `awaiting_proof`, import `proof.module`.

For the demand example with zero relative tolerance, a checked objective of 3 and a matching bound, the following `Final.lean` uses [Proof.lean](../lean/agent/Proof.lean). Replace `RIFTGoal.G3` with the current module.

```lean
import Proof
import RIFTGoal.G3
theorem solution : RIFT.Goal baseModel.denote := direct
#print axioms solution
```

Alternatively, after a session call to `HiGHS.solve baseModel` or `CPSAT.solve baseModel` reports a global lower bound of at least 3, this theorem meets the same goal.

```lean
import BaseModel
import RIFTGoal.G3
theorem solution (h : RIFT.IsLowerBound baseModel.denote 3) :
    RIFT.Goal baseModel.denote := h
```

Use explicit independent parameters or arrows for any number of `IsLowerBound m.denote L`, `IsInfeasible m.denote` and `IsUnboundedBelow m.denote` premises. Use a closed model expression such as `(block 0 9 0 9)` and an exact real numeral or fraction for `L`. State any other assumptions as lemmas you prove. The submission command stays the same. The first submission and retries require neither a new expansion nor a new solve.

```sh
mkdir -p olean
export LEAN_PATH="olean:$LEAN_PATH"
for m in BaseModel Proof Final; do lean -o "olean/$m.olean" "$m.lean" || exit 1; done
rift proof finish ./olean
```

Submit the complete custom module tree, including any `.olean.private` and `.olean.server` files. Keep trusted libraries and generated goals outside it. The final theorem and all its dependencies must be free of `sorry`, `admit`, `sorryAx` and unauthorized axioms. You may use `native_decide`, `decide +native` and `bv_decide` (import `Std.Tactic.BVDecide`). Replay records and trusts their native checks without rerunning them. Check `proof.status` and `proof.last_error` for the Replay verdict. Correct rejected submissions and recompile before retrying. Read [result semantics](result-semantics.md) for the scope of verification.

## Run the integration tests

After [setup](installation.md#prepare-lean), use the release's pinned Python and offline wheel cache. From the release directory run the following, with `deps` set to the platform-specific directory under `$RIFT_DATA_DIR/dependencies` that contains `python/` and `wheelhouse/`.

```sh
work=$(mktemp -d)
uv venv --offline --python "$deps/python/bin/python3" "$work/venv"
uv pip install --offline --no-index --no-deps --no-build --python "$work/venv/bin/python" "$deps"/wheelhouse/*.whl
"$work/venv/bin/python" lean/tests/run.py
```

For a source checkout, pass `--checker /absolute/path/to/rift-solchecker --rift /absolute/path/to/rift`. The suite builds proofs, checks invalid inputs, exercises both solvers, verifies candidates against the three MPS files and tests independent Replay and isolated binding. `--no-bind` skips the platform-dependent binding tests.
