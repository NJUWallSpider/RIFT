"""Black-box tests for the resident Lean checker. No Agent paths on its search path."""
import json
import os
from pathlib import Path
import subprocess
import time


def check_arguments(compile_module, replay, folder, agent, lean, run):
    # Compare the actual autoParam used by solve against the independently
    # replayed premise. The two modules never import each other.
    compile_module("Block", """import BaseModel
open RIFT
def block (data : Fin 2 → Rat) (k : Nat) (_ : Int) (_ : Rat) (_ : Bool)
    (_ : String) (_ : Fin 10) (_ : Option (Nat × Bool)) :=
  build (.fin 2) (fun i => data i + k) colName
def prices (i : Nat) (j : Fin 2) : Rat := price j + i
""")
    (folder / "Request.lean").write_text("""import Block
open RIFT Lean
def emit (m : Model (Fin 2)) (o : Solver.Origin m := by riftCaptureModel) : IO Unit :=
  IO.println (toJson o.term).compress
def main (args : List String) : IO Unit := do
  let k := args.head!.toNat!
  let b := args == ["7"]
  let m := block price k (-2) (3/6) b args.head! ⟨k % 10, Nat.mod_lt _ (by decide)⟩ (some (k,b))
  emit m
  for i in args.map String.toNat! do
    emit (block price i (-2) (1/2) true "7" 7 (some (7,true)))
  emit (block price (3+4) (-2) (1/2) true "7" 7 (some (7,true)))
  for i in args.map String.toNat! do
    emit (block (prices i) 7 (-2) (1/2) true "7" 7 (some (7,true)))
""")
    raw = run([lean, "--run", "Request.lean", "7"], folder, agent)
    terms = [json.loads(line) for line in raw.splitlines()]
    assert len(terms) == 4 and terms[0] == terms[1] == terms[2], raw
    replay("BaseModel", "Block", model=terms[3])
    assert b'prices' in (folder / ".model-0").read_bytes()
    replay("BaseModel", "Block", model=terms[0])
    app = (folder / ".model-0").read_bytes()
    deps = (folder / ".deps-0").read_bytes()
    assert b'price' in app and b'toNat!' not in app
    compile_module("Values", """import Block
import Proof
import RIFTGoal.G3
open RIFT
theorem solution
    (_ : IsLowerBound (block price 7 (-2) (1/2) true "7" 7 (some (7,true))).denote 0)
    (_ : IsLowerBound (block price (3+4) (-2) (3/6) true "7" ⟨7, by decide⟩ (some (3+4,true))).denote 0)
    (_ : IsLowerBound (block price "7".toNat! (-2) (1/2) true "7" 7 (some (7,true))).denote 0)
    (_ : IsLowerBound (block price 7 (-2) (1/2) false "7" 7 (some (7,true))).denote 0) :
    RIFT.Goal baseModel.denote := direct
""")
    reply = replay("BaseModel", "Block", "Proof", "Values")
    assert reply["model_groups"] == [0, 0, 0, 0], reply
    assert (folder / ".deps-0").read_bytes() == deps
    assert [((folder / f".model-{i}").read_bytes() == app) for i in range(4)] == [
        True, True, False, False]


def check_duplicates(compile_module, replay, folder, term, bound):
    compile_module("Grid", """import BaseModel
def cost : Nat → Nat
  | 0 => 7
  | n+1 => n
""")
    for name in ("East", "West", "North"):
        compile_module(name, f"import Grid\ntheorem test{name} : cost 0 = 7 := by simp [cost]\n")
    # RIFT's full import already has the equations generated again here
    # by a module importing only Semantics (the 0062 case).
    compile_module("Vertices", """import RIFT.Semantics
theorem vertex : RIFT.Domain.binary.denote 0 := by simp [RIFT.Domain.denote]
""")
    compile_module("Joined", """import Proof
import East
import West
import North
import Vertices
import RIFTGoal.G3
theorem solution : RIFT.Goal baseModel.denote :=
  (And.intro ⟨testEast, testWest, testNorth, vertex⟩ direct :
    ((cost 0 = 7) ∧ (cost 0 = 7) ∧ (cost 0 = 7) ∧ RIFT.Domain.binary.denote 0) ∧ _).2
""")
    shared = ("BaseModel", "Grid", "East", "West", "North", "Vertices")
    modules = (*shared, "Proof", "Joined")
    a = replay(*modules)
    b = replay(*reversed(modules))
    assert a["declarations"] == b["declarations"] and not a["native_axioms"]
    assert (folder / ".base-model").read_bytes() == bound
    replay(*shared, binding="BaseModel")
    assert (folder / ".base-model").read_bytes() == bound
    replay(*shared, model=term)
    replay(*modules, "East", error="duplicate_declaration")
    compile_module("Other", "import Proof\nimport RIFTGoal.G3\n"
                   "theorem solution : RIFT.Goal baseModel.denote := direct\n")
    replay("BaseModel", "Proof", "Final", "Other", error="duplicate_declaration")
    replay(*modules, "Other", error="duplicate_declaration")
    for decl in ["theorem testEast : cost 0 = 7 := by sorry",
                 "theorem testEast : True := trivial",
                 "axiom testEast : cost 0 = 7",
                 "def testEast := 7"]:
        compile_module("Other", "import Grid\n" + decl + "\n")
        replay(*modules, "Other", error="duplicate_declaration")
        replay("Other", *modules, error="duplicate_declaration")
    compile_module("Other", "theorem RIFT.Domain.denote.eq_2 : True := trivial\n")
    replay(*modules, "Other", error="duplicate_declaration")
    replay("BaseModel", "Proof", "Final", "Other", error="trusted_module_override")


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

        def replay(*modules, error=None, goal="G3", model=None, known=(), binding=None):
            request = {"directory": str(folder), "modules": modules, "goal": "RIFTGoal." + goal}
            if binding is not None:
                request.update(goal="", binding=binding)
            if model is not None:
                request.update(goal="", model=model, cachedRoots=known)
            print(json.dumps(request), file=worker.stdin, flush=True)
            line = worker.stdout.readline()
            assert line, f"Replay exited on {request}"
            reply = json.loads(line)
            if error:
                assert error in reply.get("error", ""), (error, reply)
            else:
                assert "error" not in reply and reply["declarations"] > 0, reply
                assert reply["dependencies"] == list(modules)
                if binding is not None:
                    assert reply["base_module"] == binding
                elif model is None:
                    assert reply["solution_module"] in modules and isinstance(reply["premises"], list)
                else:
                    assert reply["model_groups"] == [0]
            return reply

        start = time.monotonic()
        compile_module("RIFTGoal.G3", "import RIFT\ndef RIFT.Goal {D : Type} (P : RIFT.Problem D) "
                       ": Prop := RIFT.IsLowerBound P (3 : ℝ)\n", True)
        print(f"Goal compilation {time.monotonic() - start:.3f}s", flush=True)
        model = (library / "agent/BaseModel.lean").read_text()
        proof = (library / "agent/Proof.lean").read_text()
        compile_module("BaseModel", model)
        replay("BaseModel", binding="Other", error="binding_mismatch")
        replay("BaseModel", binding="BaseModel")
        identity = folder / ".base-model"
        bound = identity.read_bytes()
        identity.unlink()
        compile_module("Proof", proof)
        guide = (library / "agent/README.md").read_text()
        example = guide.split("```lean\nimport Proof\n", 1)[1].split("```", 1)[0]
        compile_module("Final", "import Proof\n" + example)
        multi = ("BaseModel", "Proof", "Final")
        print("Multi-module replay", replay(*multi), flush=True)
        assert identity.read_bytes() == bound
        # The enclosing module can change independently of the model.
        compile_module("BaseModel", model + "\ntheorem unrelated : True := trivial\n")
        replay(*multi)
        assert identity.read_bytes() == bound
        # The same proof still typechecks after changing a column name. The
        # host must see a different identity even though the theorem is valid.
        compile_module("BaseModel", model.replace('"X"', '"Z"'))
        replay(*multi)
        assert identity.read_bytes() != bound
        compile_module("BaseModel", model)
        assert not list(folder.glob(".model-*")) and not list(folder.glob(".deps-*"))
        conditional = guide.split("```lean\nimport BaseModel\nimport RIFTGoal.G3\n", 1)[1].split("```", 1)[0]
        compile_module("Conditional", "import BaseModel\nimport RIFTGoal.G3\n" + conditional)
        assert replay("BaseModel", "Conditional")["premises"] == [
            {"kind": "lower_bound", "required": "3/1"}]
        assert identity.read_bytes() == bound
        # A checked solve registration and the final theorem agree without
        # importing the proof into the exporter or evaluating the model.
        term = json.loads((folder / ".model-0").read_text())
        deps = folder / ".deps-0"
        original = deps.read_bytes()
        deps.unlink()
        replay("BaseModel", model=term)
        assert deps.read_bytes() == original
        roots = json.loads((folder / ".roots").read_text())
        deps.unlink()
        replay("BaseModel", model=term, known=[roots])
        assert not deps.exists()
        replay("BaseModel", model={"nat": {"value": 1}}, error="model_identity")
        replay("BaseModel", model={"const": {"name": "notRegistered", "levels": []}},
               error="model_identity")
        replay("BaseModel", "Conditional")
        assert deps.read_bytes() == original
        replay("BaseModel", "Final", error="missing_module")
        replay("BaseModel", "Proof", error="missing_theorem")
        replay(*multi, goal="G4", error="stale_goal")
        replay("RIFT", error="trusted_module_override")
        compile_module("Duplicate", model)
        replay(*multi, "Duplicate", error="duplicate_declaration")
        check_duplicates(compile_module, replay, folder, term, bound)
        check_arguments(compile_module, replay, folder, agent, lean, run)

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
        # Kernel success here only proves the implication. The host checks
        # each returned condition against a managed solve before accepting it.
        for arg in ["(h : True)", "{h : RIFT.IsLowerBound baseModel.denote 3}",
                    "(n : ℝ) (h : RIFT.IsLowerBound baseModel.denote n)",
                    "(h : RIFT.IsInfeasible baseModel.denote) (e : h = h)",
                    "(h : RIFT.IsLowerBound baseModel.denote |(-2 : ℝ)|)"]:
            compile_module("Test", header + f"theorem solution {arg} : {ty} := direct\n")
            replay("BaseModel", "Proof", "Test", error="goal_mismatch")
        compile_module("Test", header + "local instance : OfNat ℝ 7 := ⟨0⟩\n"
                       f"theorem solution (_ : RIFT.IsLowerBound baseModel.denote 7) : {ty} := direct\n")
        replay("BaseModel", "Proof", "Test", error="goal_mismatch")
        compile_module("Test", header + """open RIFT
theorem solution (h : IsLowerBound baseModel.denote 3)
    (_ : IsLowerBound (build (.fin 2) price colName).denote (-1.5 / 2))
    (_ : IsLowerBound baseModel.denote ((-3/7 : Rat) : ℝ))
    (_ : IsLowerBound baseModel.denote (((-5 : Int) : ℝ) + ((2 : Nat) : ℝ)))
    (_ : IsUnboundedBelow baseModel.denote) :
    IsInfeasible baseModel.denote → RIFT.Goal baseModel.denote := fun _ => h
""")
        result = replay("BaseModel", "Proof", "Test")
        assert result["model_groups"] == [0, 1, 0, 0, 0, 0]
        assert result["premises"] == [
            {"kind": "lower_bound", "required": "3/1"},
            {"kind": "lower_bound", "required": "-3/4"},
            {"kind": "lower_bound", "required": "-3/7"},
            {"kind": "lower_bound", "required": "-3/1"},
            {"kind": "unbounded", "required": None}, {"kind": "infeasible", "required": None}]
        compile_module("Test", header + f"theorem solution (_ : RIFT.IsLowerBound baseModel.denote 3) : {ty} := by sorry\n")
        replay("BaseModel", "Proof", "Test", error="sorryAx")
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
            assert not result["premises"]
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
