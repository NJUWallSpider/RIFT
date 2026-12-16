"""Real Adaptive sandbox fixture. Uses only the public OR-Tools API."""

import contextlib
import io
import json
import os
from pathlib import Path

from ortools.sat.python import cp_model as cp

os.environ["RIFT_CP_BROKER_STRICT"] = "1"
m = cp.CpModel()
x = m.new_int_var(0, 2, "x" * 13000)  # more than one Model frame
y = m.new_bool_var("y")
m.add(x + y >= 3)
a = m.new_interval_var(0, x, x, "a")
b = m.new_interval_var(3 - 2 * y, 2 * y, 3, "b")
h = m.new_fixed_size_interval_var(0, 1, "h")
m.add_no_overlap_2d([a, b], [h, h])
s = cp.CpSolver()
s.parameters.max_time_in_seconds = 1
s.parameters.num_workers = 4  # host in this test is capped at two
s.parameters.use_timetabling_in_no_overlap_2d = True
s.parameters.use_energetic_reasoning_in_no_overlap_2d = True
s.parameters.use_area_energetic_reasoning_in_no_overlap_2d = True
s.parameters.use_try_edge_reasoning_in_no_overlap_2d = True
s.parameters.stop_after_first_solution = True
s.parameters.cp_model_presolve = False
m.minimize(0)
s.parameters.log_search_progress = True
log = io.StringIO()
with contextlib.redirect_stdout(log):
    status = s.solve(m)
assert "INFEASIBLE" in log.getvalue() and not s.response_proto.solve_log
assert m.has_objective()
m.clear_objective()
s.parameters.log_search_progress = False
assert status == cp.INFEASIBLE and s.status_name(status) == "INFEASIBLE"
assert s.rift_task_id and len(s.rift_fact_ids) == 1 and s.wall_time > 0
Path("broker.json").write_text(json.dumps([s.rift_task_id, s.rift_fact_ids[0]]))

# Replacing names and search settings doesn't change the mathematical query.
m.proto.variables[0].name = "x"
s.parameters.random_seed = 42
s.parameters.use_area_energetic_reasoning_in_no_overlap_2d = False
assert s.Solve(m) == cp.INFEASIBLE and s.wall_time == 0 and s.rift_fact_ids

m = cp.CpModel()
x = m.new_int_var(0, 3, "x")
y = m.new_bool_var("y")
m.add(x == 2).only_enforce_if(~y)
m.add(y == 0)
m.add_all_different(x, y)
a = m.new_fixed_size_interval_var(x, 2, "a")
b = m.new_optional_fixed_size_interval_var(2, 2, y, "b")
m.add_no_overlap([a, b])
m.add_cumulative([a, b], [1, 1], 1)
s.parameters.log_search_progress = True
s.parameters.log_to_stdout = False
s.parameters.log_to_response = True
assert s.solve(m) == cp.OPTIMAL
assert "OPTIMAL" in s.response_proto.solve_log
s.parameters.log_search_progress = False
assert s.value(x) == 2 and not s.boolean_value(y) and s.num_branches >= 0
assert s.rift_task_id and not s.rift_fact_ids and not s.rift_fallback_reason

# No synthetic facts and no silent parameter changes on fallback.
os.environ.pop("RIFT_CP_BROKER_STRICT")
s.parameters.max_number_of_conflicts = 100
warnings = io.StringIO()
with contextlib.redirect_stderr(warnings):
    for _ in range(2):
        assert s.solve(m) == cp.OPTIMAL and "max_number_of_conflicts" in s.rift_fallback_reason
        assert not s.rift_task_id and not s.rift_fact_ids
assert warnings.getvalue().count("max_number_of_conflicts") == 1
del s
s = cp.CpSolver()
s.log_callback = lambda message: None
assert s.solve(m) == cp.OPTIMAL and "callbacks" in s.rift_fallback_reason
s.log_callback = None
s.parameters.stop_after_first_solution = True
m.maximize(x)
assert s.solve(m) == cp.OPTIMAL and s.objective_value == 2
assert "objective" in s.rift_fallback_reason and not s.rift_task_id and not s.rift_fact_ids
