import mpmath
import networkx
import numpy
import numba
import pandas
import sympy
from highspy import Highs, HighsModelStatus


solution = numpy.linalg.solve([[2.0, 0.0], [0.0, 3.0]], [4.0, 9.0])
assert numpy.allclose(solution, [2.0, 3.0])
assert pandas.Series([1, 2, 3]).sum() == 6
assert networkx.shortest_path_length(networkx.path_graph(3), 0, 2) == 2
x = sympy.Symbol("x")
assert sympy.factor(x**2 - 1) == (x - 1) * (x + 1)
assert mpmath.sqrt(4) == 2


@numba.njit
def double(value):
    return 2 * value


assert double(21) == 42

highs = Highs()
assert highs.version() == "1.16.0"
highs.setOptionValue("output_flag", False)
highs.addVar(1.0, 3.0)
highs.changeColCost(0, 1.0)
highs.run()
assert highs.getModelStatus() == HighsModelStatus.kOptimal
assert highs.getObjectiveValue() == 1.0
