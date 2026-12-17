import importlib.metadata
import importlib.util
import os
from pathlib import Path
import sys
import sysconfig
import tempfile

import absl
import bitarray
import dateutil
import gmpy2
import google.protobuf
import immutabledict
import llvmlite
import mpmath
import networkx
import numba
import numpy
import pandas
import pytz
import six
import sympy
import typing_extensions
import tzdata
import z3
from highspy import Highs, HighsModelStatus
from ortools.graph.python import max_flow
from ortools.linear_solver import pywraplp
from ortools.sat.python import cp_model
from scipy import optimize, sparse


assert sys.version_info[:3] == (3, 13, 18)
assert not sysconfig.get_config_var("Py_GIL_DISABLED")
assert importlib.util.find_spec("pip") is None
assert len(list(importlib.metadata.distributions())) == 21

threads = min(int(os.environ.get("NUMBA_NUM_THREADS", 2)), numba.config.NUMBA_NUM_THREADS)
numba.set_num_threads(threads)
if hasattr(os, "sched_getaffinity"):
    assert threads <= len(os.sched_getaffinity(0))


@numba.njit(parallel=True)
def vector_sum(values):
    result = 0
    for i in numba.prange(len(values)):
        result += values[i]
    return result


assert vector_sum(numpy.arange(64)) == 2016
assert numba.get_num_threads() == threads
solution = numpy.linalg.solve([[2.0, 0.0], [0.0, 3.0]], [4.0, 9.0])
assert numpy.allclose(solution, [2.0, 3.0])
assert sparse.eye_array(2, format="csr").nnz == 2
linprog = optimize.linprog([1.0], A_ub=[[-1.0]], b_ub=[-0.5], method="highs")
assert linprog.success and linprog.fun == 0.5
milp = optimize.milp([1.0], integrality=[1], bounds=optimize.Bounds([0.5], [2.0]))
assert milp.success and milp.fun == 1.0

assert pandas.Series([1, 2, 3]).sum() == 6
assert networkx.shortest_path_length(networkx.path_graph(3), 0, 2) == 2
assert bitarray.bitarray("1011").count() == 3
assert sympy.Rational(1, 3) + sympy.Rational(1, 6) == sympy.Rational(1, 2)
assert gmpy2.mpq(1, 3) + gmpy2.mpq(1, 6) == gmpy2.mpq(1, 2)
assert mpmath.sqrt(4) == 2

mps = """NAME RIFT_TEST
ROWS
 N OBJ
 G FLOOR
COLUMNS
 X OBJ 1 FLOOR 1
RHS
 RHS1 FLOOR 1
ENDATA
"""
highs = Highs()
assert highs.version() == "1.16.0"
highs.setOptionValue("output_flag", False)
highs.setOptionValue("threads", threads)
with tempfile.TemporaryDirectory() as directory:
    path = Path(directory) / "smoke.mps"
    path.write_text(mps)
    highs.readModel(str(path))
    highs.run()
assert highs.getModelStatus() == HighsModelStatus.kOptimal
assert highs.getObjectiveValue() == 1.0
if os.environ.get("RIFT_PROOF_MODE") == "solver":
    assert highs.rift_fact_ids, highs.rift_fallback_reason
    import subprocess
    impossible = cp_model.CpModel()
    impossible.add(impossible.new_bool_var("x") >= 2)
    search = cp_model.CpSolver()
    assert search.solve(impossible) == cp_model.INFEASIBLE
    assert search.rift_fact_ids, search.rift_fallback_reason
    assert search.solve(impossible) == cp_model.INFEASIBLE and search.rift_cache_hit
    subprocess.run(["rift", "broker", "fact", search.rift_fact_ids[0]], check=True, capture_output=True)


cp = cp_model.CpModel()
cp_x = cp.new_int_var(0, 3, "x")
cp.add(2 * cp_x >= 3)
cp.minimize(cp_x)
cp_solver = cp_model.CpSolver()
cp_solver.parameters.num_workers = threads
assert cp_solver.solve(cp) == cp_model.OPTIMAL and cp_solver.value(cp_x) == 2

scip = pywraplp.Solver.CreateSolver("SCIP")
assert scip is not None
assert scip.SetNumThreads(threads)
scip_x = scip.IntVar(0, 3, "x")
scip.Add(2 * scip_x >= 3)
scip.Minimize(scip_x)
assert scip.Solve() == pywraplp.Solver.OPTIMAL and scip_x.solution_value() == 2

flow = max_flow.SimpleMaxFlow()
flow.add_arc_with_capacity(0, 1, 3)
flow.add_arc_with_capacity(1, 2, 2)
assert flow.solve(0, 2) == flow.OPTIMAL and flow.optimal_flow() == 2

z3_x = z3.Int("x")
solver = z3.Solver()
solver.add(z3_x >= 1, z3_x <= 1)
assert solver.check() == z3.sat and solver.model()[z3_x].as_long() == 1
solver.add(z3_x > 1)
assert solver.check() == z3.unsat

print(f"CPython {sys.version.split()[0]}, HiGHS {highs.version()}, {scip.SolverVersion()}, Z3 {z3.get_version_string()}")
