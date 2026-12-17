"""Trusted local feasibility oracle. Input is computed by RiftMPS, never agent JSON."""
import importlib.metadata as metadata
import json
import math
import sys
from fractions import Fraction


def integral(row):
    lo, hi, terms = row
    den = math.lcm(*(a[1] for _, a in terms))
    if den.bit_length() > 62:
        raise ValueError("row scale exceeds CP-SAT limits")
    return (None if lo is None else math.ceil(Fraction(*lo) * den),
            None if hi is None else math.floor(Fraction(*hi) * den),
            [(i, a * (den // b)) for i, (a, b) in terms])


def cp_sat(cols, rows):
    from ortools.sat.python import cp_model
    model = cp_model.CpModel()
    xs = []
    for integer, lo, hi in cols:
        if not integer or not lo or not hi:
            raise ValueError("CP-SAT requires finite integral domains")
        xs.append(model.new_int_var(math.ceil(Fraction(*lo)), math.floor(Fraction(*hi)), ""))
    for lo, hi, terms in map(integral, rows):
        expr = sum(a * xs[i] for i, a in terms)
        if lo is not None:
            model.add(expr >= lo)
        if hi is not None:
            model.add(expr <= hi)
    if model.validate():
        raise ValueError("invalid CP-SAT model")
    solver = cp_model.CpSolver()
    solver.parameters.num_search_workers = 1
    return solver.solve(model) == cp_model.INFEASIBLE


def highs(cols, rows):
    import highspy
    solver = highspy.Highs()
    ok = highspy.HighsStatus.kOk

    def require(status):
        if status != ok:
            raise ValueError("HiGHS rejected model or options")

    def exact(pair, sign=1):
        if pair is None:
            return sign * highspy.kHighsInf
        q = Fraction(*pair)
        x = float(q)
        if q != x or abs(x) > 1e12 or (x and abs(x) <= 1e-9):
            raise ValueError("unsafe HiGHS coefficient, scale the auxiliary model")
        return x

    require(solver.setOptionValue("output_flag", False))
    require(solver.setOptionValue("threads", 1))
    for i, (integer, lo, hi) in enumerate(cols):
        require(solver.addVar(exact(lo, -1), exact(hi)))
        if integer:
            require(solver.changeColIntegrality(i, highspy.HighsVarType.kInteger))
    for lo, hi, terms in rows:
        require(solver.addRow(exact(lo, -1), exact(hi), len(terms),
                              [i for i, _ in terms], [exact(a) for _, a in terms]))
    require(solver.run())
    return solver.getModelStatus() == highspy.HighsModelStatus.kInfeasible


if __name__ == "__main__":
    backend = sys.argv[1]
    package, version, solve = {
        "cp-sat": ("ortools", "9.15.6755", cp_sat),
        "highs": ("highspy", "1.16.0", highs),
    }[backend]
    if metadata.version(package) != version:
        sys.exit(f"expected {package}=={version}")
    if not solve(*json.load(sys.stdin)):
        sys.exit("broker did not establish infeasibility")
    print(f"{package}=={version}")
