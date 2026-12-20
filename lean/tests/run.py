"""Integration tests for an installed RIFT Lean library, Python environment and checker."""
from __future__ import annotations

import argparse
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from fractions import Fraction

from replay import check_replay

HERE = Path(__file__).resolve().parent
LIBRARY = HERE.parent
API = LIBRARY / "agent"
EXAMPLES = LIBRARY.parent / "examples"
sys.path.insert(0, str(LIBRARY))
import bind  # noqa: E402
import solver  # noqa: E402


def run(args, cwd, env, *, success=True):
    result = subprocess.run(args, cwd=cwd, env=env, text=True, capture_output=True, timeout=420)
    if (result.returncode == 0) != success:
        raise AssertionError(f"{args[0]} exited {result.returncode} in {cwd}\n"
                             f"{result.stdout}\n{result.stderr}")
    return result.stdout


def configure(project):
    config = os.environ.copy()
    prefix = config.get("RIFT_LEAN_PREFIX") or run(
        ["lean", "--print-prefix"], project, config).strip()
    packages = Path(config.get("RIFT_MATHLIB_PACKAGES", project / ".lake/packages")).resolve()
    roots = [project / ".lake/build/lib/lean", Path(prefix) / "lib/lean",
             *sorted(packages.glob("*/.lake/build/lib/lean"))]
    if not (roots[0] / "RIFT.olean").is_file():
        raise SystemExit(f"run lean/setup.sh first or set --project, missing {roots[0]}/RIFT.olean")
    manifest = json.loads((LIBRARY / "lake-manifest.json").read_text())
    mathlib = next(p["rev"] for p in manifest["packages"] if p["name"] == "mathlib")
    config.update(LEAN_PATH=os.pathsep.join([*(str(p) for p in roots), "."]),
                  LEAN_NUM_THREADS="2", RIFT_LEAN_PREFIX=prefix, RIFT_MATHLIB_REVISION=mathlib,
                  RIFT_TOOLCHAIN=(LIBRARY / "lean-toolchain").read_text().strip(),
                  RIFT_BINDING_REVISION="1",
                  RIFT_PYTHON=sys.executable, RIFT_SOLVER_ADAPTER=str(LIBRARY / "solver.py"),
                  RIFT_LIBRARY_HASH=bind.digest(roots[0] / "RIFT.olean"),
                  RIFT_MODEL_BACKENDS="highs,cpSat", RIFT_SOLVER_THREADS="2")
    config.pop("RIFT_SOLVER_ARTIFACTS", None)
    config.pop("RIFT_SOLVER_SERVICE", None)
    release = (project / ".rift-built").read_text().strip()
    native = project / "native" / release / "rift-export"
    assert os.access(native, os.X_OK) and bind.digest(native) == release
    config["RIFT_EXPORT_BIN"] = str(native)
    return config, Path(prefix) / "bin/lean"


def compile_examples(work, env, lean):
    for name in ["Demand", "First", "Ranged", "Schedule", "Proofs", "LargeTransfer",
                 "Checks", "Solve", "CP"]:
        source = name + ".lean"
        location = API if name in ("Ranged", "Schedule") else HERE
        (work / source).write_bytes((location / source).read_bytes())
        out = run([lean, "-s", "131072", "-o", name + ".olean", source], work, env)
        if name in ("Proofs", "LargeTransfer"):
            checks = (work / source).read_text().count("#print axioms ")
            reports = [line for line in out.splitlines() if "depends on axioms" in line]
            assert len(reports) == checks > 0 and all(
                line.endswith("[propext, Classical.choice, Quot.sound]") for line in reports), out
        assert "warning:" not in out, out
    assert not (work / ".rift-solves").exists(), "compilation triggered solver IO"
    print("Compiled API, proofs and validation tests without invoking solvers.", flush=True)


def check_native_failures(work, env):
    # Exercise a real, valid model with an intentionally failing toolchain.
    root = work / "broken"
    (root / "bin").mkdir(parents=True)
    compiler = root / "bin/leanc"
    compiler.write_text("#!/bin/sh\necho 'compiler probe' >&2\nexit 37\n")
    compiler.chmod(0o755)
    config = {**env, "LEAN_SYSROOT": str(root), "RIFT_NATIVE_TMP": str(root)}
    cmd = [env["RIFT_EXPORT_BIN"], "Demand", "Demand.base"]
    proc = subprocess.run(cmd, cwd=work, env=config, capture_output=True, text=True, timeout=60)
    assert proc.returncode and "leanc exited 37: compiler probe" in proc.stderr, proc
    assert not proc.stdout and not (root / "loaded").exists()
    config.pop("RIFT_NATIVE_TMP")
    proc = subprocess.run(cmd, cwd=work, env=config, capture_output=True, text=True, timeout=60)
    assert proc.returncode and "missing RIFT_NATIVE_TMP" in proc.stderr, proc
    config.pop("RIFT_EXPORT_BIN")
    proc = subprocess.run([sys.executable, "-I", LIBRARY / "bind.py", "--serve", "Demand"],
                          cwd=work, env=config, capture_output=True, text=True, timeout=15)
    assert proc.returncode and "missing or non-executable native rift-export" in proc.stderr, proc
    print("Rejected failed native compilation and incomplete native setup.", flush=True)


def check_quickstart(work, env, lean):
    folder = work / "quickstart"
    folder.mkdir()
    for name in ("BaseModel.lean", "Proof.lean", "Solve.lean"):
        (folder / name).write_bytes((API / name).read_bytes())
    run([lean, "-o", "BaseModel.olean", "BaseModel.lean"], folder, env)
    proof = run([lean, "Proof.lean"], folder, env)
    assert "sorryAx" not in proof and "depends on axioms" in proof
    guide = (API / "README.md").read_text()
    snippets = re.findall(r"^```lean\n(.*?)^```$", guide, re.MULTILINE | re.DOTALL)
    assert snippets, "missing Lean examples in the Adaptive quick reference"
    for i, snippet in enumerate(snippets):
        if "import RIFTGoal." in snippet:
            continue  # compiled against a host goal by check_replay
        source = folder / f"Example{i}.lean"
        source.write_text(snippet)
        example = run([lean, source.name], folder, env)
        assert "warning:" not in example, example
    assert not (folder / ".rift-solves").exists()
    for backend, solver in (("highs", "highs"), ("cp-sat", "cpSat")):
        out = run([lean, "--run", "Solve.lean", backend], folder, env)
        receipt = json.loads((folder / out.splitlines()[-1] / "receipt.json").read_text())
        assert receipt["solver"] == solver
        assert receipt["raw"]["bestBound"] == "3/1" and receipt["raw"]["status"] == "optimalReported"
    print("Checked Adaptive quickstart, direct proof, both solvers and both relaxation theorems.", flush=True)


def check_solutions(work, env, lean, checker):
    # A workspace file of the same name must not override the fixed adapter or package imports.
    for name in ["solver.py", "highspy.py", "ortools.py"]:
        (work / name).write_text("raise RuntimeError('workspace import')\n")
    out = run([lean, "--run", "Solve.lean"], work, env)
    seen = set()
    for line in out.splitlines():
        model, location = line.split(" ", 1)
        path = work / location
        receipt = json.loads((path / "receipt.json").read_text())
        solver = receipt["solver"]
        seen.add((model, solver))
        assert receipt["requestId"] == path.name and receipt["solverVersion"]
        assert receipt["adapterHash"] == bind.digest(LIBRARY / "solver.py")
        assert receipt["modelHash"] == bind.digest(path / "model.jsonl")
        native = "native.json" if solver == "highs" else "native.txt"
        backend = "backend.mps" if solver == "highs" else "backend.bin"
        assert (path / native).stat().st_size > 0
        assert receipt["backendModelHash"] == bind.digest(path / backend)
        assert receipt["options"]["seed"] == 7 and receipt["options"]["threads"] == 1
        raw = receipt["raw"]
        assert raw["status"] == "optimalReported" and raw["objective"] == raw["bestBound"]
        objective = Fraction(raw["objective"])
        columns = [row[1] for row in map(json.loads, (path / "model.jsonl").read_text().splitlines())
                   if row[0] == "c"]
        solution = path / "candidate.sol"
        solution.write_text(f"=obj= {float(objective):.17g}\n" + "".join(
            f"{name} {float(Fraction(x)):.17g}\n" for name, x in
            zip(columns, raw["incumbent"], strict=True)))
        quality = json.loads(run([checker, EXAMPLES / f"{model}.mps", solution], work, env))
        assert quality["objective"] == objective, quality
        print(f"{model} · {solver} · MIPLIB accepted objective {objective}", flush=True)
    assert seen == {(model, solver) for model in ("first", "demand", "ranged")
                    for solver in ("highs", "cpSat")}
    run([lean, "--run", "CP.lean"], work, env)
    print("Checked LP, MILP, infeasibility, unboundedness, CP primitives and unsupported inputs.",
          flush=True)
    receipt = json.loads(next((work / ".rift-solves").glob("*/receipt.json")).read_text())
    cmd = [sys.executable, "-I", LIBRARY / "solver.py", "highs", json.dumps(receipt["options"]), "-"]
    for override, detail in [({"RIFT_MODEL_BACKENDS": "cpSat"}, "not authorized"),
                             ({"RIFT_SOLVER_THREADS": "0"}, "thread budget exceeded")]:
        error = subprocess.run(cmd, cwd=work, env={**env, **override}, capture_output=True, text=True)
        assert error.returncode and detail in error.stderr, error


def expect_difference(original, expanded, detail):
    proc = subprocess.run([os.environ["RIFT_COMPARATOR"], "model", "compare", original, expanded],
                          capture_output=True, text=True, timeout=30)
    assert proc.returncode and detail in proc.stderr, (detail, proc)


def check_comparator(work, exact):
    expect_difference(exact["first"], exact["demand"], "column X domain")
    expect_difference(exact["demand"], exact["first"], "column X domain")

    def changed(detail, *edits, omit_row=False):
        model = list(map(json.loads, exact["demand"].read_text().splitlines()))
        for indices, value in edits:
            entry = model
            for i in indices[:-1]:
                entry = entry[i]
            entry[indices[-1]] = value
        if omit_row:
            model[0][5] -= 1
            model.pop()
        test = work / "changed.jsonl"
        test.write_text("".join(json.dumps(line) + "\n" for line in model))
        expect_difference(exact["demand"], test, detail)

    # Changing Y's cost preserves the optimum. A comparison by objective value would miss it.
    changed("column Y objective", ((3, 1, 1, 1), "5"))
    changed("column X objective", ((1, 1), "Y"), ((2, 1), "X"))
    changed("missing row DEMAND", omit_row=True)
    # -X - Y ≤ -3 is mathematically equivalent, but not the original G row.
    changed("use .ge", ((4, 2), "L"), ((4, 3), "-3"), ((4, 4), [[0, "-1"], [1, "-1"]]))
    changed("row DEMAND: MPS=G 3, Lean=G 4", ((4, 3), "4"))
    changed("row DEMAND, column Y", ((4, 4, 1, 1), "9007199254740993/9007199254740992"))
    changed("sense/offset", ((0, 2), "max"))
    changed("sense/offset", ((0, 3), "1/100000000000000000000000"))
    changed("column index", ((3, 1, 0, 0), 2))
    changed("duplicate term", ((3, 1), [[0, "1"], [1, "2"], [1, "2"]]))
    changed("zero term", ((3, 1, 0, 1), "0"))
    changed("duplicate column", ((1, 1), "Y"))
    print("Checked exact mismatch diagnostics and malformed records.", flush=True)


def check_bindings(work, env, exact):
    def submit(tag, files, module, decl, model="demand", error=None, *, prepared=False, threads=2):
        folder = work / tag
        folder.mkdir()
        archive = folder / "archive.jsonl"
        archive.write_text("".join(json.dumps(item) + "\n" for item in sorted(files.items())))
        settings = {**env, "RIFT_SESSION_ID": "test-session", "LEAN_NUM_THREADS": str(threads),
                    "RIFT_MODEL_ID": bind.digest(EXAMPLES / f"{model}.mps")}
        cmd = [sys.executable, "-I", LIBRARY / "bind.py"]
        if prepared:
            request = [str(archive), module, decl, 1, "snapshot"]
            proc = subprocess.run([*cmd, "--prepare", exact[model]], cwd=folder, env=settings,
                                  input=json.dumps(request) + "\n", text=True,
                                  capture_output=True, timeout=420)
            assert (proc.returncode == 0) == (error is None), (proc.stdout, proc.stderr)
            if not error:
                assert proc.stdout.startswith("PASS:"), proc.stdout
        else:
            run([*cmd, archive, module, decl, exact[model]], folder, settings, success=error is None)
        receipt = json.loads((folder / "receipt.json").read_text())
        assert receipt["revision"] == 1 and receipt["toolchain"] == env["RIFT_TOOLCHAIN"]
        assert receipt["exporter"] == "native"
        assert receipt["model_snapshot_hash"] == bind.digest(archive)
        assert receipt["exact_original_hash"] == bind.digest(exact[model])
        if error:
            assert receipt["verdict"] == "failed" and error in receipt["detail"], receipt
        else:
            assert receipt["verdict"] == "passed" and receipt["dependencies"].keys() == files.keys()
            assert receipt["expanded_exact_hash"] == bind.digest(folder / "expanded.jsonl")
            expected = [1, 0] if model == "ranged" else [0, 1]
            assert receipt["variable_map"] == expected
            assert receipt["model_execution"] == "native", (folder / "compile.log").read_text()
        print(f"{tag} · {receipt['verdict']} (expected)", flush=True)
        return receipt

    demand = (HERE / "Demand.lean").read_text()
    first = (HERE / "First.lean").read_text()
    ranged = (API / "Ranged.lean").read_text()
    api = {"BaseModel": (API / "BaseModel.lean").read_text()}
    api_receipt = submit("ApiBinding", api, "BaseModel", "baseModel")
    # A local structure and a generic array accessor both need compiler metadata.
    linked = {**api, "Linked": """import BaseModel
structure Table (α : Type) where
  size : Nat
  get : Nat → α
def table {α : Type} [Inhabited α] (xs : List α) : Table α :=
  let a := xs.toArray
  ⟨a.size, fun i => a[i]!⟩
def costs := table ([1, 2] : List Rat)
def instanceModel := build (.fin 2) (fun i => costs.get i.val) colName
"""}
    linked_receipt = submit("PreparedLinked", linked, "Linked", "instanceModel", prepared=True)
    assert linked_receipt["expanded_exact_hash"] == api_receipt["expanded_exact_hash"]
    submit("ApiBuilder", api, "BaseModel", "build", error="expected a closed")
    accepted = submit("Demand", {"Demand": demand}, "Demand", "Demand.base")
    # Sparse index membership uses a native proof of Nodup, as in binpack.
    sparse = """import Demand
open RIFT
def rows := IndexSpace.ofList [0] (by native_decide)
def candidate : Model (Fin 2) := { Demand.base with
  groups := #[Family.on rows fun _ => ⟨"DEMAND", .ge (.var 0 + .var 1) (.const 3)⟩] }
"""
    native = submit("NativeIndex", {"Demand": demand, "Sparse": sparse}, "Sparse", "candidate")
    assert native["expanded_exact_hash"] == accepted["expanded_exact_hash"]
    checks = "import Std.Tactic.BVDecide\n" + demand + """
def candidate := (fun (_ : ∀ x y : BitVec 8, x &&& (x ||| y) = x)
    (_ : 1 + 2 = (3 : Nat)) => Demand.base) (by intro x y; bv_decide) (by decide +native)
"""
    checked = submit("NativeChecks", {"Demand": checks}, "Demand", "candidate")
    assert checked["expanded_exact_hash"] == accepted["expanded_exact_hash"]
    pair = {"Demand": demand, "First": first}
    ordinary = submit("First", pair, "First", "First.base", "first")
    prepared = submit("Prepared", pair, "First", "First.base", "first", prepared=True)
    for key in ("dependencies", "model_decl_identity", "expanded_exact_hash", "variable_map"):
        assert ordinary[key] == prepared[key], key
    submit("Ranged", {"Ranged": ranged}, "Ranged", "Ranged.base", "ranged")
    submit("Cross", {"Demand": demand}, "Demand", "Demand.base", "first", "column X domain")
    submit("PreparedCross", {"Demand": demand}, "Demand", "Demand.base", "first",
           "column X domain", prepared=True)
    # No user-defined entry point or initialization should run in the export process.
    extra = demand + '\ninitialize IO.println "unexpected initializer"\n' \
        'def main : IO Unit := IO.println "unexpected main"\n'
    updated = submit("NoInit", {"Demand": extra}, "Demand", "Demand.base", threads=1)
    assert accepted["model_decl_identity"] != updated["model_decl_identity"]
    assert accepted["expanded_exact_hash"] == updated["expanded_exact_hash"]

    def reject(tag, code, error):
        submit(tag, {"Demand": demand + "\n" + code + "\n"}, "Demand", "candidate", error=error)

    reject("WrongType", "def candidate := 4", "expected a closed")
    reject("Unsafe", "unsafe def candidate := Demand.base", "unsafe")
    reject("ImplementedBy", "def replacement := Demand.base\n"
           "@[implemented_by replacement] def candidate := Demand.base", "implemented_by")
    reject("Axiom", "axiom untrustedModel : RIFT.Model (Fin 2)\n"
           "noncomputable def candidate := untrustedModel", "unsupported axiom")
    reject("FakeNative", "axiom bad._native.native_decide.ax_1 : False\n"
           "noncomputable def candidate : RIFT.Model (Fin 2) := False.elim bad._native.native_decide.ax_1",
           "unsupported axiom")
    reject("NativeDependency", "def impl := 0\n@[implemented_by impl] def key := 0\n"
           "def candidate := (fun (_ : key = 0) => Demand.base) (by native_decide)", "implemented_by")
    reject("Incomplete", "def candidate : RIFT.Model (Fin 2) := by sorry", "unsupported axiom")
    reject("Denied", f"#eval IO.FS.readFile {json.dumps(str(exact['demand']))}\n"
           "def candidate := Demand.base", "Lean exited")
    submit("Shadow", {"RIFT.Wire": demand}, "RIFT.Wire", "Demand.base", error="cannot shadow")
    submit("Traversal", {"../path": demand}, "Demand", "Demand.base", error="invalid Lean name")


def check_export_worker(work, env, lean):
    """A changed column can share the body. Changed rows and objectives cannot."""
    folder = work / "batch"
    folder.mkdir()
    (folder / "exports").mkdir()
    (folder / "Batch.lean").write_text("""import RIFT
open RIFT
def batch (cap rhs price : Nat) : Model (Fin 2) where
  index := .fin 2
  column i := ⟨if cap = 0 then "x" else s!"x{i.val}", .integer (.finite 0) (.finite cap)⟩
  objective := ⟨.min, (price : Rat) * Affine.var 0⟩
  groups := #[Family.on (.fin 1) fun _ => ⟨"row", .ge (.var 1) (.const rhs)⟩]
def main : IO Unit := do
  for (c,r,p) in [(1,2,3), (4,2,3), (4,5,3), (4,5,6)] do
    Wire.exportModel (batch c r p)
""")
    run([lean, "-o", "Batch.olean", "Batch.lean"], folder, env)
    expected = run([lean, "--run", "Batch.lean"], folder, env).splitlines(keepends=True)
    assert len(expected) == 20
    (folder / ".native").write_text("[]")
    cmd = [sys.executable, "-I", "-B", LIBRARY / "bind.py", "--serve", "Batch"]
    with subprocess.Popen(cmd, cwd=folder, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as worker:
        def submit(args):
            expr = {"const": {"name": "batch", "levels": []}}
            for n in args:
                expr = {"app": {"fn": expr, "arg": {"nat": {"value": n}}}}
            (folder / ".model-0").write_text(json.dumps(expr))
            print("highs", file=worker.stdin, flush=True)
            return worker.stdout.readline().strip()

        for i, args in enumerate([(1, 2, 3), (4, 2, 3), (4, 5, 3), (4, 5, 6)]):
            response = submit(args)
            assert response == ("reused" if i == 1 else "ok"), response
            assert (folder / "exports/model.jsonl").read_text() == "".join(expected[5*i:5*i+5])
        # Even a cache hit must validate all newly constructed columns.
        assert "duplicateName" in submit((0, 5, 6))
        worker.stdin.close()
        assert worker.wait(timeout=60) != 0
        log = worker.stderr.read()
        assert "duplicateName" in log, log
        assert log.count("model dependencies in") == 1, log
    print("Checked worker output, shared linear rows and cache invalidation.", flush=True)


def check_lp_dual():
    # The rounded-down row price is weaker than the optimal objective. No
    # tolerance or rounding may promote it to the stronger bound.
    def model(lower):
        return io.StringIO("\n".join(json.dumps(row) for row in [
            ["rift-linear", 1, "min", "7/2", 1, 1],
            ["c", "x", "real", lower, None], ["o", [[0, "1/3"]]],
            ["r", "row", "G", "1/1", [[0, "1/1"]]],
        ]))

    y = 1 / 3
    assert solver.lp_bound(model("0/1"), [y]) == Fraction(7, 2) + Fraction(y) < Fraction(23, 6)
    assert solver.lp_bound(model(None), [y]) is None
    assert solver.lp_bound(model("0/1"), [-1.0]) is None


def main():
    base = Path.home() / "Library/Application Support/rift" if sys.platform == "darwin" else (
        Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local/share")) / "rift")
    data = Path(os.environ.get("RIFT_DATA_DIR", base))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--project", type=Path, default=data / "lean/4.36.0")
    parser.add_argument("--rift", type=Path, default=os.environ.get(
        "RIFT_COMPARATOR", LIBRARY.parent / "bin/rift"))
    parser.add_argument("--checker", type=Path, default=os.environ.get(
        "RIFT_SOLCHECKER_PATH", LIBRARY.parent / "bin/rift-solchecker"))
    parser.add_argument("--no-bind", action="store_true", help="skip platform-specific isolation tests")
    args = parser.parse_args()
    os.environ["RIFT_COMPARATOR"] = str(args.rift.resolve(strict=True))
    env, lean = configure(args.project.resolve())
    checker = args.checker.resolve(strict=True)
    check_lp_dual()
    with tempfile.TemporaryDirectory(prefix="rift-tests-") as tmp:
        work = Path(tmp).resolve()
        exact = {}
        for model in ["demand", "first", "ranged"]:
            exact[model] = work / f"{model}.jsonl"
            exact[model].write_text(run([checker, "--exact", EXAMPLES / f"{model}.mps"], work, env))
        check_comparator(work, exact)
        compile_examples(work, env, lean)
        check_native_failures(work, env)
        check_quickstart(work, env, lean)
        check_replay(work, env, lean, run)
        check_solutions(work, env, lean, checker)
        if not args.no_bind:
            check_export_worker(work, env, lean)
            check_bindings(work, env, exact)


if __name__ == "__main__":
    main()
