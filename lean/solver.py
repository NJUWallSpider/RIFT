"""Fixed RIFT adapters. Session solves run in a managed process outside the Agent workspace."""
from __future__ import annotations

import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import socket
import struct
import sys
import tempfile
import time
import uuid
from fractions import Fraction
from functools import lru_cache


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def dump(path, obj):
    path.write_text(json.dumps(obj, ensure_ascii=False, allow_nan=False, separators=(",", ":")))


def number(x):
    """Preserve exact rational bounds and all the bits of native binary64 results."""
    if isinstance(x, Fraction):
        return f"{x.numerator}/{x.denominator}"
    if x is None or not math.isfinite(x):
        return None
    n, d = x.as_integer_ratio()
    return f"{n}/{d}"


@lru_cache(maxsize=65536)
def rational(s):
    require(isinstance(s, str), "expected a rational string")
    # The wire encoder sends normalized numerator/denominator pairs. Avoid
    # Fraction's general decimal parser for the common exact representation.
    num, slash, den = s.partition("/")
    if slash and den.isdecimal() and num.removeprefix("-").isdecimal():
        return Fraction(int(num), int(den))
    return Fraction(s)


@lru_cache(maxsize=65536)
def floating(s):
    # CPython performs correctly rounded integer division directly. The
    # canonical wire has already reduced these fractions in Lean.
    require(isinstance(s, str), "expected a rational string")
    num, slash, den = s.partition("/")
    if slash and den.isdecimal() and num.removeprefix("-").isdecimal():
        q = int(num)
        x = q / int(den)
    else:
        q = rational(s)
        x = float(q)
    require(math.isfinite(x), "non-finite coefficient")
    require(x or not q, f"binary64 underflow for {s}")
    return x


@lru_cache(maxsize=65536)
def integer(s):
    q = rational(s)
    require(q.denominator == 1 and -(2**63) <= q.numerator < 2**63,
            f"CP-SAT expected an int64 value, got {s}")
    return q.numerator


def options(obj):
    require(set(obj) == {"timeLimitMs", "threads", "seed", "relativeGap", "absoluteGap"},
            "invalid solver options")
    for field in ("timeLimitMs", "threads", "seed"):
        require(type(obj[field]) is int and obj[field] >= 0, f"invalid {field}")
    require(obj["threads"] > 0 and obj["timeLimitMs"] > 0 and obj["seed"] <= 2**31 - 1,
            "time and threads must be positive, seed must fit 31 bits")
    if "RIFT_SOLVER_THREADS" in os.environ:
        require(obj["threads"] <= int(os.environ["RIFT_SOLVER_THREADS"]), "thread budget exceeded")
    for field in ("relativeGap", "absoluteGap"):
        if obj[field] is not None:
            require(floating(obj[field]) >= 0, f"negative {field}")
    return obj


def record(stream, tag):
    row = json.loads(next(stream, "null"))
    require(type(row) is list and row and row[0] == tag, f"expected {tag} record")
    return row[1:]


def model(stream, tag):
    version, sense, offset, n, m = record(stream, tag)
    require(version == 1 and sense in ("min", "max") and n >= 0 and m >= 0, "bad model header")
    columns = [record(stream, "c") for _ in range(n)]
    costs, = record(stream, "o")
    require(len({c[0] for c in columns}) == n, "duplicate column name")
    return sense, offset, columns, costs, m


def raw(status, native, incumbent=None, objective=None, bound=None):
    return dict(status=status, nativeStatus=native, objective=number(objective),
                bestBound=number(bound), incumbent=None if incumbent is None else
                [number(x) for x in incumbent])


def submit(backend, cfg, data, root):
    """Freeze imported custom modules. No model key or expansion comes from the client."""
    origin = json.loads(Path(data).read_text())
    if "unsupported" in origin["model"]:
        raise ValueError(origin["model"]["unsupported"]["reason"])
    workspace = Path(os.environ["RIFT_WORKSPACE"]).resolve()
    roots = [Path(p).resolve() for p in os.environ["LEAN_PATH"].split(os.pathsep) if p]
    with tempfile.TemporaryFile() as archive:
        for name in sorted(set(origin["modules"])):
            stem = name.replace(".", "/") + ".olean"
            src = next((p / stem for p in roots if (p / stem).is_file()), None)
            if src is None or not src.resolve().is_relative_to(workspace):
                continue
            for suffix in ("", ".server", ".private"):
                part = Path(str(src) + suffix)
                if not part.is_file():
                    continue
                rel = (stem + suffix).encode()
                archive.write(struct.pack("<HQ", len(rel), part.stat().st_size))
                archive.write(rel)
                with part.open("rb") as f:
                    shutil.copyfileobj(f, archive)
        require(archive.tell(), "import a compiled model module in your solve script")
        require(archive.tell() <= 512 * 1024 * 1024, "model modules exceed the 512 MiB limit")
        queue(backend, cfg, root, origin["model"], archive)


def queue(backend, cfg, root, model_term, archive):
    request = str(uuid.uuid4())
    header = json.dumps(dict(protocol_version=int(os.environ["RIFT_PROTOCOL_VERSION"]),
                             request_id=request, model_id=os.environ["RIFT_MODEL_ID"],
                             type="solve_model", backend=backend, options=cfg,
                             model=model_term, archive_bytes=archive.tell())).encode()
    require(len(header) <= 64 * 1024,
            "model application exceeds 64 KiB. Move large data into the imported model module")

    def send(out):
        out.write(struct.pack(">I", len(header)) + header)
        archive.seek(0)
        shutil.copyfileobj(archive, out)
        out.flush()

    def receive(stream):
        size, = struct.unpack(">I", stream.read(4))
        reply = json.loads(stream.read(size))
        require(reply["request_id"] == request and reply["accepted"], reply.get("detail"))
        return reply["detail"]

    if "RIFT_REPORT_MAILBOX" in os.environ:
        mailbox = Path(os.environ["RIFT_REPORT_MAILBOX"])
        temp = mailbox / "requests" / (request + ".tmp")
        with temp.open("xb") as out:
            send(out)
        temp.rename(temp.with_suffix(".request"))
        path = mailbox / "replies" / (request + ".reply")
        deadline = time.monotonic() + 120
        while not path.exists():
            require(time.monotonic() < deadline, "solver queue acknowledgment timed out")
            time.sleep(0.02)
        with path.open("rb") as stream:
            key = receive(stream)
    else:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
            conn.settimeout(120)
            conn.connect(os.environ["RIFT_REPORT_SOCKET"])
            with conn.makefile("rwb") as stream:
                send(stream)
                key = receive(stream)

    receipt = root / key / "receipt.json"
    error = root / (key + ".error")
    while not receipt.exists():
        if error.exists():
            raise ValueError(error.read_text())
        time.sleep(0.04)
    print(receipt.read_text())


def lp_bound(stream, multipliers):
    """Use exact input rationals and c - Aᵀy. Never use an LP incumbent as a bound."""
    stream.seek(0)
    sense, offset, columns, costs, count = model(stream, "rift-linear")
    require(len(multipliers) == count, "wrong dual dimension")
    reduced = [Fraction()] * len(columns)
    for i, k in costs:
        reduced[i] = rational(k)
    value = rational(offset)
    for multiplier in multipliers:
        _, relation, b, terms = record(stream, "r")
        if not math.isfinite(multiplier):
            return None
        y = Fraction(multiplier)
        if not y:
            continue
        if relation != "E" and (relation == "G") != ((y > 0) == (sense == "min")):
            return None
        value += y * rational(b)
        for i, k in terms:
            reduced[i] -= y * rational(k)
    for r, (_, _, lo, hi) in zip(reduced, columns, strict=True):
        if r:
            endpoint = lo if (r > 0) == (sense == "min") else hi
            if endpoint is None:
                return None
            value += r * rational(endpoint)
    return value


def highs(stream, cfg, folder):
    import highspy as hs

    sense, offset, columns, costs, m = model(stream, "rift-linear")
    solver = hs.Highs()
    _, infinite_bound = solver.getOptionValue("infinite_bound")
    _, infinite_cost = solver.getOptionValue("infinite_cost")

    def finite_bound(value, name):
        x = floating(value)
        if abs(x) >= infinite_bound:
            raise ValueError(f"HiGHS would treat a finite bound on {name} as infinite")
        return x

    lp = hs.HighsLp()
    n = len(columns)
    lp.num_col_, lp.num_row_ = n, m
    lp.sense_ = hs.ObjSense.kMinimize if sense == "min" else hs.ObjSense.kMaximize
    lp.offset_ = floating(offset)
    lp.col_names_ = [col[0] for col in columns]
    objective = [0.0] * n
    for i, q in costs:
        require(0 <= i < n, "bad objective column")
        objective[i] = floating(q)
        if abs(objective[i]) >= infinite_cost:
            raise ValueError(f"HiGHS infinite cost for {columns[i][0]}")
    lp.col_cost_ = objective
    lower, upper, types = [], [], []
    for name, kind, lo, hi in columns:
        if kind not in ("int", "real"):
            raise ValueError(f"unsupported HiGHS domain for {name}")
        types.append(hs.HighsVarType.kInteger if kind == "int" else hs.HighsVarType.kContinuous)
        lower.append(-hs.kHighsInf if lo is None else finite_bound(lo, name))
        upper.append(hs.kHighsInf if hi is None else finite_bound(hi, name))
    lp.col_lower_, lp.col_upper_ = lower, upper
    mip = hs.HighsVarType.kInteger in types
    if mip:
        lp.integrality_ = types
    names, lhs, rhs, starts, indices, values = [], [], [], [0], [], []
    for _ in range(m):
        name, relation, b, terms = record(stream, "r")
        if relation not in ("E", "G", "L"):
            raise ValueError(f"invalid relation in {name}")
        names.append(name)
        bound = finite_bound(b, name)
        lhs.append(-hs.kHighsInf if relation == "L" else bound)
        rhs.append(hs.kHighsInf if relation == "G" else bound)
        for i, k in terms:
            if not 0 <= i < n:
                raise ValueError(f"bad column in {name}")
            indices.append(i)
            values.append(floating(k))
        starts.append(len(indices))
    lp.row_names_, lp.row_lower_, lp.row_upper_ = names, lhs, rhs
    lp.a_matrix_.format_ = hs.MatrixFormat.kRowwise
    lp.a_matrix_.start_, lp.a_matrix_.index_, lp.a_matrix_.value_ = starts, indices, values
    settings = {"output_flag": False, "threads": cfg["threads"], "random_seed": cfg["seed"],
                "time_limit": cfg["timeLimitMs"] / 1000}
    for key, option in [("relativeGap", "mip_rel_gap"), ("absoluteGap", "mip_abs_gap")]:
        if cfg[key] is not None:
            settings[option] = floating(cfg[key])
    for key, value in settings.items():
        require(solver.setOptionValue(key, value) == hs.HighsStatus.kOk, f"invalid option {key}")
    require(solver.passModel(lp) != hs.HighsStatus.kError, "HiGHS rejected the model")
    require(solver.getNumNz() == len(indices), "HiGHS discarded matrix entries")
    backend = folder / "backend.mps"
    require(solver.writeModel(str(backend)) != hs.HighsStatus.kError, "cannot archive HiGHS model")
    result = solver.run()
    require(result != hs.HighsStatus.kError, "HiGHS failed")
    native = solver.getModelStatus()
    status = {
        "kOptimal": "optimalReported", "kInfeasible": "infeasibleReported",
        "kUnbounded": "unboundedReported", "kUnboundedOrInfeasible": "infeasibleOrUnbounded",
        "kInterrupt": "interrupted", "kHighsInterrupt": "interrupted", "kTimeLimit": "timeLimit",
        "kMemoryLimit": "resourceLimit", "kIterationLimit": "resourceLimit",
        "kSolutionLimit": "resourceLimit", "kModelError": "invalid",
    }.get(native.name, "error" if result == hs.HighsStatus.kError else "unknown")
    info, sol = solver.getInfo(), solver.getSolution()
    values = obj = best = None
    if sol.value_valid and info.primal_solution_status == hs.SolutionStatus.kSolutionStatusFeasible:
        values, obj = sol.col_value, info.objective_function_value
        if status == "unknown":
            status = "feasibleReported"
    source = None
    if mip and info.valid and native.name in ("kOptimal", "kTimeLimit", "kSolutionLimit",
                                               "kIterationLimit", "kMemoryLimit"):
        best, source = info.mip_dual_bound, "mip_dual_bound"
    elif not mip and status == "optimalReported" and info.valid and sol.dual_valid:
        best, source = lp_bound(stream, sol.row_dual), "lp_dual_rational"
    dump(folder / "native.json", {"modelStatus": native.name, "runStatus": result.name,
         "solution": values, "objective": obj, "bestBound": number(best),
         "rowDual": sol.row_dual if source == "lp_dual_rational" else None,
         "elapsed": solver.getRunTime(), "parameters": settings})
    result = raw(status, native.name, values, obj, best)
    result["boundSource"] = source if result["bestBound"] else None
    return result, solver.version(), backend


def cp_sat(stream, cfg, folder):
    import ortools
    from ortools.sat.python import cp_model as cp

    sense, offset, columns, costs, count = model(stream, "rift-cp")
    m, variables = cp.CpModel(), []
    for name, kind, *data in columns:
        if kind == "int":
            lo, hi = data
            require(lo is not None and hi is not None, f"unbounded CP-SAT domain: {name}")
            lo, hi = integer(lo), integer(hi)
            require(lo <= hi, f"empty interval for {name}")
            var = m.new_bool_var(name) if (lo, hi) == (0, 1) else m.new_int_var(lo, hi, name)
        elif kind == "set":
            var = m.new_int_var_from_domain(cp.Domain.from_intervals(data[0]), name)
        else:
            raise ValueError(f"continuous CP-SAT variable: {name}")
        variables.append(var)

    def variable(i):
        require(type(i) is int and 0 <= i < len(variables), f"invalid variable index {i}")
        return variables[i]

    def expr(e):
        constant, pairs = e
        return cp.LinearExpr.weighted_sum([variable(i) for i, _ in pairs],
                                          [integer(k) for _, k in pairs]) + integer(constant)

    def literal(lit):
        i, positive = lit
        return variable(i) if positive else variable(i).Not()

    def task(t):
        start, size, end, presence = t
        a, b, c = expr(start), expr(size), expr(end)
        # Enforce nonnegativity explicitly even for affine sizes.
        if presence is None:
            m.add(b >= 0)
            return m.new_interval_var(a, b, c, "")
        p = literal(presence)
        m.add(b >= 0).only_enforce_if(p)
        return m.new_optional_interval_var(a, b, c, p, "")

    bools = {"boolOr": m.add_bool_or, "boolAnd": m.add_bool_and,
             "boolXor": m.add_bool_xor, "exactlyOne": m.add_exactly_one,
             "atMostOne": m.add_at_most_one}

    def add(row, guards=()):
        tag, *args = row
        if tag == "enforced":
            return add(args[1], (*guards, literal(args[0])))
        # Creating inner intervals would otherwise unconditionally restrict their domains.
        if guards and tag in ("interval", "noOverlap", "noOverlap2D", "cumulative"):
            raise ValueError(f"unsupported enforcement on {tag}; use optional intervals")
        if tag == "linear":
            e, lo, hi = args
            constraint = m.add_linear_constraint(expr(e), cp.INT_MIN if lo is None else integer(lo),
                                                 cp.INT_MAX if hi is None else integer(hi))
        elif tag in bools:
            constraint = bools[tag]([literal(l) for l in args[0]])
        elif tag == "allDifferent":
            constraint = m.add_all_different([expr(e) for e in args[0]])
        elif tag == "element":
            constraint = m.add_element(expr(args[0]), [expr(e) for e in args[1]], expr(args[2]))
        elif tag == "table":
            constraint = m.add_allowed_assignments([expr(e) for e in args[0]], args[1])
        elif tag == "interval":
            task(args[0])
            return None
        elif tag == "noOverlap":
            constraint = m.add_no_overlap([task(t) for t in args[0]])
        elif tag == "noOverlap2D":
            constraint = m.add_no_overlap_2d([task(t) for t in args[0]], [task(t) for t in args[1]])
        elif tag == "cumulative":
            ds, cap = [expr(d) for d in args[1]], expr(args[2])
            m.add(cap >= 0)
            for interval, demand in zip(args[0], ds, strict=True):
                nonnegative = m.add(demand >= 0)
                if interval[3] is not None:
                    nonnegative.only_enforce_if(literal(interval[3]))
            constraint = m.add_cumulative([task(t) for t in args[0]], ds, cap)
        elif tag == "circuit":
            constraint = m.add_circuit([(i, j, literal(lit)) for i, j, lit in args[0]])
        elif tag == "automaton":
            constraint = m.add_automaton([expr(e) for e in args[0]], *args[1:])
        else:
            raise ValueError(f"unsupported CP constraint {tag}")
        if guards:
            constraint.only_enforce_if(*guards)
        return constraint

    for _ in range(count):
        name, row = record(stream, "cp")
        try:
            con = add(row)
            if con is not None:
                con.with_name(name)
        except (IndexError, TypeError, ValueError, OverflowError) as exc:
            raise ValueError(f"constraint {name}: {exc}") from exc

    coefficients = [rational(k) for _, k in costs]
    convert = integer if all(q.denominator == 1 for q in [rational(offset), *coefficients]) else floating
    objective = cp.LinearExpr.weighted_sum([variable(i) for i, _ in costs],
                                          [convert(k) for _, k in costs]) + convert(offset)
    (m.minimize if sense == "min" else m.maximize)(objective)
    invalid = m.validate()
    require(not invalid, f"invalid or unsupported CP-SAT model: {invalid}")
    backend = folder / "backend.bin"
    require(m.export_to_file(str(backend)), "cannot archive CP-SAT model")
    solver = cp.CpSolver()
    solver.parameters.max_time_in_seconds = cfg["timeLimitMs"] / 1000
    solver.parameters.num_search_workers = cfg["threads"]
    solver.parameters.random_seed = cfg["seed"]
    if cfg["relativeGap"] is not None:
        solver.parameters.relative_gap_limit = floating(cfg["relativeGap"])
    if cfg["absoluteGap"] is not None:
        solver.parameters.absolute_gap_limit = floating(cfg["absoluteGap"])
    status = solver.solve(m)
    statuses = {cp.OPTIMAL: "optimalReported", cp.FEASIBLE: "feasibleReported",
                cp.INFEASIBLE: "infeasibleReported", cp.MODEL_INVALID: "invalid", cp.UNKNOWN: "unknown"}
    values = obj = best = None
    if status in (cp.FEASIBLE, cp.OPTIMAL):
        values = [solver.value(var) for var in variables]
        obj = solver.objective_value
        best = solver.best_objective_bound if costs else rational(offset)
    (folder / "native.txt").write_text(f"{solver.parameters}\n{solver.response_proto}\n")
    result = raw(statuses[status], solver.status_name(status), values, obj, best)
    source = "best_objective_bound" if costs else "constant_objective"
    result["boundSource"] = source if result["bestBound"] else None
    return result, ortools.__version__, backend


def main(backend, opts, data):
    require(backend in ("highs", "cpSat"), "unknown backend")
    policy = os.environ.get("RIFT_MODEL_BACKENDS")
    if policy is not None:
        require(backend in policy.split(","), f"{backend} is not authorized for this session")
    cfg = options(json.loads(opts))
    if "RIFT_SOLVER_SERVICE" in os.environ:
        return submit(backend, cfg, data, Path(os.environ["RIFT_SOLVER_SERVICE"]))
    # Standalone runs produce local diagnostics only. The host never discovers
    # records by scanning this or any other directory.
    key = os.environ.get("RIFT_HOST_REQUEST", uuid.uuid4().hex)
    folder = Path(os.environ.get("RIFT_SOLVER_ARTIFACTS", ".rift-solves")) / key
    folder.mkdir(mode=0o700, parents=True)
    path = folder / "model.jsonl"
    shutil.copyfile(data, path)
    start = time.monotonic()
    with path.open() as stream:
        result, version, actual = (highs if backend == "highs" else cp_sat)(stream, cfg, folder)
        require(stream.read(1) == "", "trailing model records")
    result["wallTimeMs"] = round((time.monotonic() - start) * 1000)
    native = folder / ("native.json" if backend == "highs" else "native.txt")
    published = Path(os.environ["RIFT_PUBLISHED_ROOT"]) / key if "RIFT_HOST_REQUEST" in os.environ else folder
    receipt = dict(version=1, sessionId=os.environ.get("RIFT_HOST_SESSION"), nativeHash=digest(native),
                   numericalPolicy="Native solver tolerances apply. Binary64 bounds are recorded "
                                   "exactly. LP dual bounds are recomputed over rationals.",
                   requestId=key, modelHash=digest(path), backendModelHash=digest(actual),
                   solver=backend, solverVersion=version, adapterHash=digest(Path(__file__)),
                   options=cfg, raw=result, evidenceId=str(published))
    if "RIFT_HOST_REQUEST" in os.environ:
        receipt.update(json.loads(os.environ["RIFT_HOST_BINDING"]))
    dump(folder / "receipt.json", receipt)
    if "RIFT_HOST_REQUEST" not in os.environ:
        print(json.dumps(receipt, allow_nan=False, separators=(",", ":")))


if __name__ == "__main__":
    try:
        main(*sys.argv[1:])
    except Exception as error:
        sys.exit(f"RIFT solver: {error}")
