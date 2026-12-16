"""Fetch Adaptive's task as data, bind it to the original and reuse it."""

import json
import os
import subprocess
from pathlib import Path

import rift_broker
import verift as v
from ortools.sat.python import cp_model as cp

assert os.environ["RIFT_CP_BROKER"] == os.environ["VERIFT_RIFT_CLIENT"]
assert getattr(cp.CpSolver.solve, "_rift", False)
os.environ["RIFT_CP_BROKER_STRICT"] = "1"
task_id, fact_id = json.loads(Path("../../adaptive/workspace/broker.json").read_bytes())
record = json.loads(subprocess.check_output(["rift-proof", "broker", "result", task_id]))
assert record["status"] == "resolved" and 1 <= record["workers"] <= 2
assert record["facts"][0]["contract"] == "cp-sat-global-v1"
model = rift_broker.cp_model(task_id)
assert len(model.variables[0].name) == 13000
source = v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))
case = v.Case.dual_bound(source, 4)
slot = case.infeasible(model, solver="cp-sat", name="strip")
claim = v.Claim.dual_bound(4)
policy = v.TrustPolicy(solvers=[v.CpSatGlobal()])
with v.Session(expected_inputs=v.ExpectedInputs(source), expected_claim=claim, policy=policy) as session:
    job = session.prepare(case)
    request = session.prefetch(job, facts=[slot], reuse="only")
    cached = request.result()
    assert cached.status == "resolved" and cached.fact_hits == 1, cached.summary()
    assert list(cached.fact_refs) == [fact_id] and cached.metrics.solver_run_us == 0
    assert cached.rift_draft and "receipt_id" not in cached and "bundle" not in cached
    # This proof uses both the source binding and the actual scheduling premise.
    path = Path(os.environ["RIFT_VERIFT_SKILL"]) / "assets/packing/proof"
    proof = v.LeanProof.from_directory(path)
    result = session.verify(job, proof=proof, reuse="only").require_accepted()
    result.require_policy(policy)
    assert result.fact_hits == 1 and result.uses[0].fact_id == fact_id
    assert result.metrics.solver_run_us == 0
    # Changing the strip constraint invalidates reuse, even with the same name.
    model.constraints[0].linear.domain[0] = 4
    other = v.Case.dual_bound(source, 4)
    other.infeasible(model, solver="cp-sat", name="strip")
    fresh = session.prepare(other)
    miss = session.prefetch(fresh, reuse="only").result()
    assert miss.code == "MISSING_FACT" and not miss.fact_refs, miss.summary()
    made = session.prefetch(fresh, time_limit=2).result()
    assert made.status == "resolved" and made.fact_hits == 0, made.summary()
    assert made.fact_refs[0] != fact_id and made.metrics.solver_run_us > 0
    assert session.prefetch(fresh, reuse="only").result().fact_hits == 1

    # When Proof explores a new model directly, prefetch can also use
    # its own search without exposing the task to Adaptive.
    m = cp.CpModel()
    m.add_all_different([m.new_bool_var(str(i)) for i in range(3)])
    solver = cp.CpSolver()
    assert solver.solve(m) == cp.INFEASIBLE and len(solver.rift_fact_ids) == 1
    probe = v.Case.dual_bound(source, 4)
    probe.infeasible(m, solver="cp-sat", name="pigeonhole")
    hit = session.prefetch(session.prepare(probe), reuse="only").result()
    assert hit.fact_hits == 1 and hit.metrics.solver_run_us == 0
    assert hit.fact_refs[0] == solver.rift_fact_ids[0]
