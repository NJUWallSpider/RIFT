"""Black-box tests for the resident Lean checker. No Agent paths on its search path."""
import json
import os
from pathlib import Path
import subprocess
import time


def check_replay(work, env, lean, run):
    library = Path(__file__).resolve().parents[1]
    roots = [str(work / "trusted"), *filter(os.path.isabs, env["LEAN_PATH"].split(os.pathsep))]
    trusted = {**env, "LEAN_PATH": os.pathsep.join(roots), "LEAN_SYSROOT": env["RIFT_LEAN_PREFIX"]}
    agent = {**trusted, "LEAN_PATH": trusted["LEAN_PATH"] + os.pathsep + "."}
    folder = work / "submitted"
    folder.mkdir()
    for name in ["Demand", "First", "Proofs"]:
        (folder / (name + ".olean")).write_bytes((work / (name + ".olean")).read_bytes())
    goals = work / "trusted" / "RIFTGoal"
    goals.mkdir(parents=True)

    def compile_module(name, text, host=False):
        root = goals.parent if host else folder
        stem = name.replace(".", "/")
        (root / (stem + ".lean")).write_text(text)
        run([lean, "-o", stem + ".olean", stem + ".lean"], root, trusted if host else agent)

    start = time.monotonic()
    with subprocess.Popen([lean, "-s", "131072", "-j2", "--run", library / "Replay.lean"],
                          cwd=work, env=trusted, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as worker:
        ready = worker.stdout.readline()
        assert ready.strip() == "ready", ready
        print(f"Replay preload {time.monotonic() - start:.3f}s", flush=True)

        def replay(*modules, error=None, goal="G3"):
            request = {"directory": str(folder), "modules": modules, "goal": "RIFTGoal." + goal}
            print(json.dumps(request), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            assert line, f"Replay exited on {request}"
            reply = json.loads(line)
            if error:
                assert error in reply.get("error", ""), (error, reply)
            else:
                assert "error" not in reply and reply["declarations"] > 0, reply
                assert reply["dependencies"] == list(modules)
            return reply

        start = time.monotonic()
        compile_module("RIFTGoal.G3", "import RIFT\ndef RIFT.Goal {D : Type} (P : RIFT.Problem D) "
                       ": Prop := RIFT.IsLowerBound P (3 : ℝ)\n", True)
        print(f"Goal compilation {time.monotonic() - start:.3f}s", flush=True)
        model = (library / "agent/BaseModel.lean").read_text()
        proof = (library / "agent/Proof.lean").read_text()
        compile_module("BaseModel", model)
        compile_module("Proof", proof)
        guide = (library / "agent/README.md").read_text()
        example = guide.split("```lean\nimport Proof\n", 1)[1].split("```", 1)[0]
        compile_module("Final", "import Proof\n" + example)
        multi = ("BaseModel", "Proof", "Final")
        print("Multi-module replay", replay(*multi), flush=True)
        replay("BaseModel", "Final", error="missing_module")
        replay("BaseModel", "Proof", error="missing_theorem")
        replay(*multi, goal="G4", error="stale_goal")
        replay("RIFT", error="trusted_module_override")
        compile_module("Duplicate", model)
        replay(*multi, "Duplicate", error="duplicate_declaration")

        header = "import Proof\nimport RIFTGoal.G3\n"
        ty = "RIFT.Goal baseModel.denote"
        for source, error in [
            (f"theorem solution : {ty} := by sorry", "sorryAx"),
            (f"theorem draft : {ty} := by admit\ntheorem solution : {ty} := draft", "sorryAx"),
            (f"axiom forged : {ty}\ntheorem solution : {ty} := forged", "forbidden_axiom"),
            ("axiom fake._native.bv_decide.ax_1_1 : decide True = true\n"
             f"theorem solution : {ty} := (fun (_ : decide True = true) => direct) "
             "fake._native.bv_decide.ax_1_1", "forbidden_axiom"),
            ("axiom fake._native.decide.ax_1_1 : false = true\n"
             f"theorem solution : {ty} := (fun (_ : false = true) => direct) "
             "fake._native.decide.ax_1_1", "forbidden_axiom"),
            ("axiom fake._native.other.ax_1_1 : decide True = true\n"
             f"theorem solution : {ty} := (fun (_ : decide True = true) => direct) "
             "fake._native.other.ax_1_1", "forbidden_axiom"),
            (f"theorem solution (h : {ty}) : {ty} := h", "goal_mismatch"),
            (f"def solution : {ty} := direct", "missing_theorem"),
            ("theorem solution : RIFT.IsLowerBound baseModel.denote 2 := by\n"
             "  intro x hx; exact le_trans (by norm_num) (direct x hx)", "goal_mismatch"),
            ("def other := build (.fin 2) (fun _ => 2) colName\n"
             "theorem solution : RIFT.Goal other.denote :=\n"
             "  boundFor (.fin 2) (fun _ => 2) colName (by intro i; norm_num)", "goal_mismatch"),
            ("theorem solution : True := trivial", "goal_mismatch"),
        ]:
            compile_module("Test", header + source + "\n")
            replay("BaseModel", "Proof", "Test", error=error)
        # Restore a clean attempt, using a tactic, extra official imports and
        # native checks on the proof path. An unrelated axiom is harmless.
        compile_module("Test", header + """import Mathlib.Data.Fintype.Pigeonhole
import Std.Tactic.BVDecide
axiom unused : False
macro "checkprice" : tactic => `(tactic| native_decide)
theorem flag : 1 + 2 = (3 : Nat) := by checkprice
theorem nativePrice : 3 + 4 = (7 : Nat) := by decide +native
theorem bits (x y : BitVec 8) : x &&& (x ||| y) = x := by bv_decide
theorem solution : RIFT.Goal baseModel.denote := by
  exact (fun (_ : 1 + 2 = (3 : Nat)) (_ : 3 + 4 = (7 : Nat))
    (_ : ∀ x y : BitVec 8, x &&& (x ||| y) = x) => direct) flag nativePrice bits
""")
        for _ in range(2):
            result = replay("BaseModel", "Proof", "Test")
            checks = result["native_axioms"]
            assert len(checks) == 3 and {n.split(".")[-2] for n in checks} == {
                "native_decide", "decide", "bv_decide"
            }, result
        print("Recorded native checks", checks, flush=True)
        compile_module("Parts", "module\npublic import RIFT\npublic def one := 1\n")
        replay(*multi, "Parts")
        (folder / "Parts.olean.private").unlink()
        replay(*multi, "Parts", error="missing_module")
        single = "import RIFTGoal.G3\nimport Mathlib.Algebra.Order.BigOperators.Group.List\n"
        single += model.split("import RIFT\n", 1)[1] + "\nopen RIFT\n" + proof.split("open RIFT\n", 1)[1]
        compile_module("Single", single + f"\ntheorem solution : {ty} := direct\n")
        replay("Single")
        # Switch goals without restarting. Reuse proofs from the library regression suite.
        for name, prop, model_name, fact in [
            ("G4", "RIFT.IsInfeasible P", "impossible", "infeasible"),
            ("G5", "RIFT.IsUnboundedBelow P", "ray", "unbounded"),
            ("G6", "RIFT.IsLowerBound P (-(5 / 2) : ℝ)", "maximize", "upper"),
        ]:
            compile_module("RIFTGoal." + name, "import RIFT\ndef RIFT.Goal {D : Type} "
                           "(P : RIFT.Problem D) : Prop := " + prop + "\n", True)
            compile_module("Qualitative", f"import Proofs\nimport RIFTGoal.{name}\n"
                           f"def baseModel := Proofs.{model_name}\n"
                           f"theorem solution : RIFT.Goal baseModel.denote := Proofs.{fact}\n")
            replay("Demand", "First", "Proofs", "Qualitative", goal=name)
        replay(*multi)
        worker.stdin.close()
        assert worker.wait(timeout=60) == 0
    print("Checked Replay isolation, imports, entry type, native checks, axiom closure and retry.", flush=True)
