"""Run in one Adaptive environment with the actual pinned Python wheels."""
import json
import os
from pathlib import Path
import subprocess
from concurrent.futures import ThreadPoolExecutor

import rift_broker
import highspy as h
from ortools.sat.python import cp_model as cp

os.environ["RIFT_CP_BROKER_STRICT"] = os.environ["RIFT_HIGHS_BROKER_STRICT"] = "1"
exe = os.environ["RIFT_CP_BROKER"]
model = cp.CpModel()
x = model.new_int_var(0, 2, "x"*20000)
model.add(x >= 3)


def search(seed):
    solver = cp.CpSolver()
    solver.parameters.random_seed = seed
    solver.parameters.log_search_progress = True
    solver.parameters.log_to_stdout = False
    solver.parameters.log_to_response = True
    assert solver.solve(model) == cp.INFEASIBLE
    assert solver.response_proto.solve_log
    return solver


with ThreadPoolExecutor(2) as pool:
    a, b = pool.map(search, [1, 1])
assert a.rift_cache_hit != b.rift_cache_hit and a.rift_task_id == b.rift_task_id
assert search(1).rift_cache_hit
assert a.rift_task_id in json.loads(subprocess.check_output([exe, "broker", "list"]))["tasks"]
assert json.loads(subprocess.check_output([exe, "broker", "result", a.rift_task_id, "--full"]))["response"]
other = search(2)
assert not other.rift_cache_hit and a.rift_fact_ids == other.rift_fact_ids
model.proto.variables[0].name = "renamed"
assert search(3).rift_fact_ids == a.rift_fact_ids
assert len(rift_broker.cp_model(a.rift_task_id).variables[0].name) == 20000
m = cp.CpModel()
x = m.new_int_var(0, 4, "x")
m.add(x == 3)
s = cp.CpSolver()
assert s.Solve(m) == cp.OPTIMAL and s.value(x) == 3 and not s.rift_fact_ids
m.maximize(x)
os.environ.pop("RIFT_CP_BROKER_STRICT")
assert s.solve(m) == cp.OPTIMAL and s.rift_fallback_reason and not s.rift_fact_ids

t = h.Highs()
t.silent()
assert t.readModel(os.environ["RIFT_MPS"]) == h.HighsStatus.kOk
assert t.run() == h.HighsStatus.kOk
assert t.getModelStatus() == h.HighsModelStatus.kOptimal
assert t.getInfo().mip_dual_bound == t.getObjectiveValue() == 4
assert t.getSolution().col_value == [2, 1]
fid = t.rift_fact_ids[0]
assert t.solve() == h.HighsStatus.kOk and t.rift_cache_hit
t.changeObjectiveOffset(3)
assert not t.rift_fact_ids
t.optimize()
assert not t.rift_cache_hit and t.getObjectiveValue() == 7 and t.rift_fact_ids != (fid,)
t.changeColBounds(0, 0, 0)
t.run()
assert t.getModelStatus() == h.HighsModelStatus.kInfeasible and t.rift_fact_ids
t.clear()
t.silent()
y = t.addVariable(lb=1, ub=4)
t.maximize(y + 2)
assert t.val(y) == 4 and t.getObjectiveValue() == 6
assert json.loads(subprocess.check_output([exe,"broker","fact",t.rift_fact_ids[0]]))["value"] == 6
t.minimize(y + 2)
assert t.val(y) == 1 and t.getObjectiveValue() == 3

# Exercise live ID expansion, including a nondecimal binary64 offset and a global constraint.
t.maximize(y + 0.1)
global_model = cp.CpModel()
global_model.add_all_different([global_model.new_bool_var(str(i)) for i in range(3)])
global_solver = cp.CpSolver()
assert global_solver.solve(global_model) == cp.INFEASIBLE


def citations(*ids):
    return "import Goal\n" + "".join(f'rift_fact "{fid}"\n' for fid in ids)


solution = Path("Solution.lean")
solution.write_text(citations(global_solver.rift_fact_ids[0], t.rift_fact_ids[0]))
import sys
sys.path.insert(0, os.environ["RIFT_TEST_PROOF_SRC"])
import verify
from types import SimpleNamespace
ids = [global_solver.rift_fact_ids[0], t.rift_fact_ids[0]]
comment = f'/- /- nested -/\nrift_fact "{fid}"\n-/\n'
assert verify.store.fact_ids(comment + citations(*ids) + '-- rift_fact "ignored"') == ids
assert not verify.store.fact_ids('import Goal\ndef s := "rift_fact"')
for bad in (["invalid"], [fid, fid], [f"{i:064x}" for i in range(65)]):
    try:
        verify.store.fact_ids(citations(*bad))
    except ValueError:
        continue
    raise AssertionError("invalid citation accepted")
draft = Path("draft")
draft.mkdir()
args = SimpleNamespace(kind="bound", value="4", sense="min", mode="solver")
verify.generate(draft,verify.load_model(Path(os.environ["RIFT_MPS"])),args,
                verify.pack(Path("."), draft=True))
lean = (draft/"Goal.lean").read_text()
assert ".allDifferent" in lean and "Rift.CP.infeasible aux0" in lean
assert "def aux1 : Rift.MPS := ⟨true," in lean
for val in (0.1, 4.1):
    n, d = val.as_integer_ratio()
    assert f"(({n} : Rat) / {d})" in lean

t.setOptionValue("solver", "simplex")
os.environ.pop("RIFT_HIGHS_BROKER_STRICT")
t.solve()
assert t.rift_fallback_reason and not t.rift_fact_ids
solution.write_text(citations(a.rift_fact_ids[0], fid) + """
open Rift
set_option maxRecDepth 8192
set_option maxHeartbeats 3000000
theorem solution : Goal := by
  intro _ hb
  let model : MPS := ⟨false, #[⟨"X", true, some 0, some 2⟩, ⟨"Y", true, some 0, some 1⟩],
    #[⟨"DEMAND", #[(0,1),(1,1)], some 3, none⟩], #[(0,1),(1,2)], 0⟩
  refine ⟨model, by decide +kernel, rfl, ?_⟩
  intro x hx
  apply hb x
  refine ⟨?_, ?_⟩
  · intro i
    have h := hx.1 i
    rcases i with ⟨i, hi⟩
    change i < 2 at hi
    rcases (show i = 0 ∨ i = 1 by omega) with rfl | rfl <;> exact h
  · intro row hr
    simp [aux1] at hr
    subst row
    exact hx.2 model.rows[0] (by simp [model])
""")
Path("bundle.json").write_text(json.dumps(verify.pack(Path("."))))

# An incomplete search is never cached as a terminal response.
tiny = cp.CpModel()
z = tiny.new_int_var(0, 1, "z")
tiny.add(z == 1)
short = cp.CpSolver()
short.parameters.max_time_in_seconds = 1e-9
for _ in range(2):
    assert short.solve(tiny) == cp.UNKNOWN and short.rift_task_id
    assert not short.rift_cache_hit and not short.rift_fact_ids
short.parameters.max_time_in_seconds = 1
assert short.solve(tiny) == cp.OPTIMAL
assert short.solve(tiny) == cp.OPTIMAL and short.rift_cache_hit


class Witness(cp.CpSolverSolutionCallback):
    def on_solution_callback(self):
        pass


assert short.solve(tiny, Witness()) == cp.OPTIMAL
assert short.rift_fallback_reason and not short.rift_fact_ids

# An unsupported local call must not accidentally retain an earlier receipt.
t.resetOptions()
t.silent()
t.setSolution(1, [0], [2.0])
t.run()
assert t.rift_fallback_reason == "setSolution" and not t.rift_fact_ids
t.clear()
assert not t.rift_task_id
