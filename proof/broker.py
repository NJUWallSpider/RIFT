"""Host worker. Accept only data, load pinned solver bindings without client hooks."""
from pathlib import Path
import importlib.metadata as metadata
import json
import math
import sys
import os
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
    return canonical_cp(str(model.proto))[1]


def exact(pair):
    if pair is None:
        return None
    q = Fraction(*pair)
    x = float(q)
    require(q == x, "inexact auxiliary MPS coefficient")
    return x


def mps_request(backend, cols, rows):
    if backend == "cp-sat":
        model = cp_sat(cols, rows)
    else:
        model = dict(cols=[[i, exact(lo), exact(hi), 0.0] for i, lo, hi in cols],
                     rows=[[exact(lo), exact(hi), [[i, exact(v)] for i, v in ts]] for lo, hi, ts in rows],
                     offset=0.0, maximize=False)
    return dict(backend=backend, model=model)


def canonical_cp(data):
    from google.protobuf import json_format, text_format
    from ortools.sat import cp_model_pb2
    from ortools.sat.python import cp_model as cp
    proto = cp_model_pb2.CpModelProto()
    if isinstance(data, str):
        text_format.Parse(data, proto)
    else:
        json_format.ParseDict(data, proto)
    if proto.HasField("objective"):
        require(proto.objective.scaling_factor in (0, 1, -1) and
                all(f.name == "scaling_factor" for f, _ in proto.objective.ListFields()),
                "expected feasibility search")
        proto.ClearField("objective")
    proto.ClearField("name")
    require(all(f.name in ("variables", "constraints") for f, _ in proto.ListFields()),
            "unsupported CP-SAT field")
    for v in proto.variables:
        v.ClearField("name")
    for row in proto.constraints:
        row.ClearField("name")
    model = cp.CpModel()
    require(model.proto.parse_text_format(text_format.MessageToString(proto)), "invalid CP model")
    error = model.validate()
    require(not error, error)
    frozen = json_format.MessageToDict(proto, preserving_proto_field_name=True)
    facts.cp_program(frozen)  # Reject constraints without an explicit Lean interpretation.
    return model, frozen


def cp_search(data, settings, workers):
    from ortools.sat.python import cp_model as cp
    model, frozen = canonical_cp(data)
    solver = cp.CpSolver()
    p = solver.parameters
    p.num_workers = workers
    p.log_to_response = True
    p.log_to_stdout = False
    for k, v in settings.items():
        if k == "time_ns":
            require(type(v) is int and 0 < v <= 1500 * 10**9, "invalid CP time limit")
            p.max_time_in_seconds = v / 10**9
        else:
            require(k in ("random_seed", "randomize_search", "log_search_progress",
                          "log_subsolver_statistics", "stop_after_first_solution", "cp_model_presolve",
                          "use_try_edge_reasoning_in_no_overlap_2d",
                          "use_timetabling_in_no_overlap_2d", "use_area_energetic_reasoning_in_no_overlap_2d",
                          "use_energetic_reasoning_in_no_overlap_2d") and type(v) in (int, bool),
                    "unsupported CP search option")
            setattr(p, k, v)
    status = solver.solve(model)
    require(status != cp.MODEL_INVALID, "invalid CP search")
    return frozen, status.name, dict(response=str(solver.response_proto)), None


def number(x):
    require(type(x) in (float, int) and x == float(x) and math.isfinite(x) and abs(x) < 1e20,
            "invalid HiGHS coefficient")
    return float(x)


def high_search(m, settings, workers):
    import highspy as h
    require(set(m) == {"cols", "rows", "offset", "maximize"} and type(m["maximize"]) is bool,
            "invalid linear snapshot")
    solver = h.Highs()

    def check(status):
        require(status == h.HighsStatus.kOk, "HiGHS rejected model or options")

    check(solver.setOptionValue("output_flag", False))
    check(solver.setOptionValue("threads", workers))
    for key, value in settings.items():
        require(key in ("random_seed", "time_limit", "mip_abs_gap", "mip_rel_gap", "mip_max_nodes",
                        "presolve", "parallel", "mip_heuristic_effort", "mip_max_improving_sols",
                        "simplex_iteration_limit", "ipm_iteration_limit", "mip_detect_symmetry")
                and type(value) in (bool, int, float, str), "unsupported HiGHS option")
        check(solver.setOptionValue(key, value))
    lp = h.HighsLp()
    lp.num_col_, lp.num_row_ = len(m["cols"]), len(m["rows"])
    lp.offset_ = number(m["offset"])
    lp.sense_ = h.ObjSense.kMaximize if m["maximize"] else h.ObjSense.kMinimize

    def bounds(pairs):
        return [(-h.kHighsInf if lo is None else number(lo),
                 h.kHighsInf if hi is None else number(hi)) for lo, hi in pairs]

    cb = bounds((lo, hi) for _, lo, hi, _ in m["cols"])
    rb = bounds((lo, hi) for lo, hi, _ in m["rows"])
    lp.col_lower_, lp.col_upper_ = [v[0] for v in cb], [v[1] for v in cb]
    lp.row_lower_, lp.row_upper_ = [v[0] for v in rb], [v[1] for v in rb]
    lp.col_cost_ = [number(c[3]) for c in m["cols"]]
    require(all(type(c[0]) is bool for c in m["cols"]), "invalid variable type")
    mip = any(c[0] for c in m["cols"])
    if mip:
        lp.integrality_ = [h.HighsVarType.kInteger if c[0] else h.HighsVarType.kContinuous
                           for c in m["cols"]]
    starts, indices, values = [0], [], []
    for _, _, row in m["rows"]:
        seen = set()
        for i, a in row:
            require(type(i) is int and 0 <= i < lp.num_col_ and i not in seen, "invalid column")
            seen.add(i)
            indices.append(i)
            values.append(number(a))
        starts.append(len(indices))
    mat = lp.a_matrix_
    mat.format_ = h.MatrixFormat.kRowwise
    mat.num_col_, mat.num_row_ = lp.num_col_, lp.num_row_
    mat.start_, mat.index_, mat.value_ = starts, indices, values
    check(solver.passModel(lp))
    require(solver.getNumNz() == len(indices), "HiGHS discarded entries")
    status = solver.run()
    require(status != h.HighsStatus.kError, "HiGHS run failed")
    state = solver.getModelStatus()
    info, sol = solver.getInfo(), solver.getSolution()
    bound = None
    if info.valid:
        if mip and state.name in ("kOptimal", "kTimeLimit", "kIterationLimit", "kSolutionLimit"):
            bound = info.mip_dual_bound
        elif not mip and state.name == "kOptimal":
            bound = solver.getObjectiveValue()
        if bound is not None and (not math.isfinite(bound) or abs(bound) >= 1e20):
            bound = None

    def fields(obj):
        def safe(v):
            return str(v) if isinstance(v, float) and not math.isfinite(v) else v
        return {k: safe(getattr(obj, k)) for k in dir(obj) if not k.startswith("_")}

    response = dict(info=fields(info), solution=fields(sol), run_status=int(status),
                    model_status=int(state), runtime=solver.getRunTime())
    return m, state.name, response, bound


def solve(request, workers):
    require(set(request) <= {"backend", "model", "search", "workers", "format"}, "unexpected request")
    backend = request["backend"]
    package, version = facts.VERSIONS[backend].split("==")
    require(metadata.version(package) == version, "wrong solver version")
    fn = cp_search if backend == "cp-sat" else high_search
    model, status, response, bound = fn(request["model"], request.get("search", {}), workers)
    fact = None
    if status in ("INFEASIBLE", "kInfeasible") or bound is not None:
        fact = dict(backend=backend, solver=facts.VERSIONS[backend], model=model,
                    kind="infeasible" if bound is None else "bound", value=bound)
        fact["fact_id"] = facts.identity(fact)
    done = status in ("INFEASIBLE", "OPTIMAL", "FEASIBLE", "kOptimal", "kInfeasible", "kUnbounded")
    result = dict(status="resolved" if done else "incomplete", backend=backend, solver_status=status,
                  fact_refs=[fact["fact_id"]] if fact else [], bound=bound)
    return result, response, fact


def main():
    if sys.argv[1] == "task":
        try:
            request = json.loads(Path("request.json").read_bytes())
            public, response, fact = solve(request, int(sys.argv[3]))
            output = facts.encode({**public, **response})
            require(len(output) <= 64 << 20, "oversized solver response")
            if fact:
                facts.publish(Path("../../facts"), fact)
            Path("response.json").write_bytes(output)
        except Exception as e:
            public = dict(status="failed", detail=str(e)[:500])
        Path("public.json").write_bytes(facts.encode(public))
        return
    # Native libraries can print directly to stdout even in silent mode.
    output = os.dup(1)
    os.dup2(2, 1)
    if sys.argv[1] == "mps":
        request = mps_request(sys.argv[3], *json.load(sys.stdin))
        wanted = dict(**request, kind="infeasible", value=None,
                      solver=facts.VERSIONS[request["backend"]])
        wanted["fact_id"] = facts.identity(wanted)
    else:
        wanted = json.load(sys.stdin)
        facts.validate(wanted)
        request = dict(backend=wanted["backend"], model=wanted["model"])
    cache = os.getenv("RIFT_FACT_CACHE")
    actual = facts.lookup(Path(cache), wanted) if cache else None
    hit = actual is not None
    if not hit:
        _, _, actual = solve(request, 1)
    require(actual and facts.supports(actual, wanted), "broker did not establish the requested fact")
    with os.fdopen(output, "wb") as stream:
        stream.write(facts.encode([actual, hit]))


if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    if sys.argv[2]:
        sys.path.append(sys.argv[2])
    import facts
    from facts import require
    main()
