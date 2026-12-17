"""Run after cargo build -p rift and configuring the proof environment."""
import gzip
import json
import os
import subprocess
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[2]
cli = [Path(os.getenv("CARGO_TARGET_DIR", root / "target")) / "debug/rift", "proof"]
folder = root / "proof/examples"
original = root / "examples/first.mps"
import sys
sys.path.insert(0, str(root / "proof"))
import verify
one = verify.pack(folder / "first")


def test(label, bundle, accept=None, *, model=original, goal="optimal", value="4", mode="native",
         reason=None):
    args = [*cli, "verify", bundle, "--model", model, "--kind", goal, "--mode", mode]
    if value:
        args += ["--value", value]
    run = subprocess.run(args, capture_output=True, text=True, timeout=180)
    if accept:
        assert run.returncode == 0, (label, run.stderr)
        assert json.loads(run.stdout)["path"] == accept
    else:
        assert run.returncode == 1 and "RIFT proof rejected:" in run.stderr, (label, run)
        if reason:
            assert reason in run.stderr, (label, run.stderr)
    print("PASS", label, flush=True)


with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp)
    packed = tmp / "evidence.json"
    # Even with an independent kernel proof, the submitted check must actually pass.
    kernel = (folder / "kernel/Solution.lean").read_text()
    solution = kernel.replace("solution : Goal := by", "solution : Goal := by\n  intro _")
    native = Path(__file__).with_name("Native.lean").read_text()
    scoped = solution.replace("  intro _", """  fail_if_success have := (inferInstance : Computations.Util.Sc Nat)
  intro _""")
    packed.write_text(json.dumps({"solution": scoped, "native": native}))
    test("native mutual recursion, scoped instances and Mathlib proofs", packed, "native")
    for label, code, reason in [
        ("foreign import", "import Lean", "unsupported native import"),
        ("elaboration", "def x : Bool := by_elab return Lean.mkConst ``true", "by_elab"),
        ("nested attribute", 'def x := f ()\nwhere\n  @[extern "f"] f (_ : Unit) := true', "only @[inline]"),
        ("replacement", "@[implemented_by check] def f (_ : String) := false", "only @[inline]"),
        ("nested tactic", "def x : True := by all_goals (trivial <;> run_tac pure ())", "unsupported Native.lean tactic"),
        ("native proof", "def x : True := by decide +native", "unsupported Native.lean tactic"),
        ("unsafe term", "def x := unsafe true", "unsafe"),
        ("Lean dependency", "import Mathlib.Tactic.Lemma\ndef x := Lean.Expr.const `True []", "imported as `meta`"),
        ("Mathlib runtime", "import Mathlib.Data.Finset.Range\ndef x := Finset.range 3", "imported as `meta`"),
        ("foreign module", "import Mathlib.Uninstalled", "unavailable native proof import"),
        ("untrusted option", "set_option compiler.checkMeta false in\ndef x := 1", "resource limits"),
        ("unsafe mutual", "mutual\n  unsafe def x := true\nend", "unsafe"),
        ("fixpoint", "def loop (n : Nat) : Option Nat := loop n\npartial_fixpoint", "terminating recursion"),
        ("unused axiom", "theorem t : False := _root_.sorryAx False false", "forbidden native"),
        ("eval in formal file", "#eval 1", "unsupported Native.lean command"),
        ("namespace escape", "end Computations", "cannot leave namespace"),
        ("native tactic", "theorem t : True := by native_decide", "native_decide"),
        ("native config", "theorem t : True := by decide (native := true)", "configuration"),
        ("external proof", 'theorem t : True := by bv_check "proof.lrat"', "bv_check"),
        ("meta conv", "import Mathlib.Tactic.Conv\ntheorem t : True := by conv => run_conv pure ()", "run_conv"),
        ("meta Qq", "import Mathlib.Tactic.Linarith\nopen Qq\ntheorem t : True := by run_tacq pure ()", "run_tacq"),
        ("eval config", "import Mathlib.Tactic.Linarith\ntheorem t : True := by aesop (config := {})", "configuration"),
        ("noncomputable dependency", "noncomputable def x : Nat := Classical.choice ⟨1⟩\ndef y := x + 1", "noncomputable"),
        ("invented helper", "def x._unsafe_rec := true", "reserved compiler name"),
    ]:
        packed.write_text(json.dumps({**one, "native": code + "\n" + one["native"]}))
        test(label, packed, reason=reason)
    packed.write_text(json.dumps(one))
    changed = tmp / "changed.mps"
    changed.write_text(original.read_text().replace("RHS1 DEMAND 3", "RHS1 DEMAND 2"))
    zipped = tmp / "first.mps.gz"
    zipped.write_bytes(gzip.compress(original.read_bytes()))
    test("gzip and exact decimal", packed, "native", model=zipped, value="4.0000")
    test("changed input", packed, model=changed)
    test("changed claim below binary64 resolution", packed, value="4.00000000000000000001")
    test("native disabled", packed, mode="kernel")
    # A kernel-valid proof of a lookalike Goal must fail comparison with the
    # actual check the host executed, even when the final claim is unchanged.
    forged = """import RiftClaim
def Computations.check (_ : String) := false
def Goal : Prop := Computations.check original = true → RiftClaim
theorem solution : Goal := by intro h; cases h
"""
    packed.write_text(json.dumps({**one, "solution": forged}))
    test("substituted check", packed, reason="lake failed")
    for label, submission in [
        ("text log", "solver said optimal"),
        ("false native", {"native": "def check (_ : String) := false", "solution": solution}),
        ("axiom injection", {"solution": "import Generated\naxiom forged : Contract\ntheorem RiftProof.goal : Contract := forged"}),
        ("native forgery", {"solution": "import Generated\naxiom binding._native.native_decide.ax_1_1 : Contract\ntheorem RiftProof.goal : Contract := binding._native.native_decide.ax_1_1"}),
        ("wrong goal", {"solution": "import Generated\ntheorem RiftProof.goal : True := trivial"}),
        ("sorry", {"solution": "import Generated\ntheorem RiftProof.goal : Contract := by sorry"}),
        ("modified native", {**one, "native": "axiom check : String → Bool"}),
    ]:
        packed.write_text(json.dumps(submission))
        test(label, packed)
    test("kernel", folder / "kernel", "kernel", mode="kernel")
    solver = folder / "solver"
    solution = Path(__file__).with_name("LegacyMPS.lean").read_text()
    for backend in ["cp-sat", "highs"]:
        fact = {"backend": backend, "mps": "@original"}
        packed.write_text(json.dumps({"solution": solution, "facts": [fact]}))
        opts = dict(goal="infeasible", value=None, mode="solver")
        test(backend, packed, "solver", model=solver / "model.mps", **opts)
        test(backend + " rejects feasible model", packed, **opts)
