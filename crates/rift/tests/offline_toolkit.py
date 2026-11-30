import mpmath
import networkx
import numpy
import numba
import sympy
from highspy import Highs, HighsModelStatus
from ortools.sat.python import cp_model
from pyscipopt import Model
from scipy.optimize import linprog


solution = numpy.linalg.solve([[2.0, 0.0], [0.0, 3.0]], [4.0, 9.0])
assert numpy.allclose(solution, [2.0, 3.0])
assert linprog([1.0], bounds=[(1.0, 3.0)], method="highs").fun == 1.0
assert networkx.shortest_path_length(networkx.path_graph(3), 0, 2) == 2
x = sympy.Symbol("x")
assert sympy.factor(x**2 - 1) == (x - 1) * (x + 1)
assert mpmath.sqrt(4) == 2


@numba.njit
def double(value):
    return 2 * value


assert double(21) == 42

highs = Highs()
highs.setOptionValue("output_flag", False)
highs.addVar(1.0, 3.0)
highs.changeColCost(0, 1.0)
highs.run()
assert highs.getModelStatus() == HighsModelStatus.kOptimal
assert highs.getObjectiveValue() == 1.0

scip = Model()
scip.hideOutput()
scip.addVar("x", vtype="I", lb=1, ub=3, obj=1)
scip.optimize()
assert scip.getStatus() == "optimal"
assert scip.getObjVal() == 1.0

problem = cp_model.CpModel()
variable = problem.NewIntVar(1, 3, "x")
problem.Minimize(variable)
solver = cp_model.CpSolver()
solver.parameters.num_search_workers = 1
assert solver.Solve(problem) == cp_model.OPTIMAL
assert solver.ObjectiveValue() == 1.0
