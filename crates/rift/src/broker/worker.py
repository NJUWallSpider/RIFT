"""Reconstruct restricted data using installed bindings. Never load client code."""
import json
import math
import os
import sys
from pathlib import Path

import verift as v


def unique(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("duplicate key")
    return obj


request = json.loads(Path("request.json").read_bytes(), object_pairs_hook=unique)
settings, builds = map(json.loads, sys.argv[1:3])
native = request["format"] == "rift-cp-search-v1"
fields = ({"format", "backend", "model", "workers", "search"} if native
          else {"format", "backend", "model", "bound", "contract"})
if (not native and request["format"] != "rift-solver-v1") or set(request) - fields:
    raise ValueError("unsupported request")
backend = request["backend"]
data = request["model"]
bound = request.get("bound")
options = {}
search, workers, seconds = None, 1, None
if native:
    search, workers = request["search"], request["workers"]
    if backend != "cp-sat" or not isinstance(search, dict) or type(workers) is not int:
        raise ValueError("invalid native search request")
    limit = int(sys.argv[4])
    if workers < 0 or limit <= 0:
        raise ValueError("invalid worker budget")
    cpus = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else os.cpu_count()
    workers = min(workers or limit, limit, cpus or 1)
    ns = search.get("time_ns", 1500_000_000_000)
    if type(ns) is not int or not 0 < ns <= 1500_000_000_000:
        raise ValueError("invalid native search time limit")
    seconds = (ns + 999_999_999) // 1_000_000_000
if bound is not None and not isinstance(bound, str):
    raise ValueError("bound must be an exact string")
if backend == "highs-mip":
    if not settings["highs_numeric"] or request.get("contract") != "highs-global-v1":
        raise ValueError("unapproved numerical contract")
    options = {"contract": "highs-global-v1"}
elif "contract" in request:
    raise ValueError("unexpected contract")

if backend == "cp-sat":
    from google.protobuf import text_format
    from ortools.sat.cp_model_pb2 import CpModelProto
    model = text_format.Parse(data, CpModelProto())
    if bound is not None or not settings["cp_sat"]:
        raise ValueError("unsupported CP-SAT contract")
elif backend in ("highs-lp-exact", "highs-mip"):
    import highspy as h
    if set(data) != {"lower", "upper", "row_lower", "row_upper", "cost", "offset",
                     "integer", "sense", "starts", "indices", "values"}:
        raise ValueError("unexpected LP fields")
    def finite(x):
        if type(x) not in (float, int) or not math.isfinite(x) or float(x) != x:
            raise ValueError("expected a finite representable coefficient")
        return x

    n, m, nnz = map(len, (data["cost"], data["row_lower"], data["values"]))
    for field, size in [("cost", n), ("integer", n), ("lower", n), ("upper", n),
                        ("row_lower", m), ("row_upper", m), ("starts", m + 1),
                        ("indices", nnz), ("values", nnz)]:
        if not isinstance(data[field], list) or len(data[field]) != size:
            raise ValueError(f"wrong length or type for {field}")
    starts = data["starts"]
    if (any(type(i) != int or i < 0 or i >= n for i in data["indices"])
            or any(type(i) != int for i in starts)
            or starts[0] != 0 or starts[-1] != nnz
            or any(a > b for a, b in zip(starts, starts[1:]))):
        raise ValueError("invalid CSR matrix")
    for key in ("cost", "values"):
        for value in data[key]:
            finite(value)
    finite(data["offset"])
    for key in ("lower", "upper", "row_lower", "row_upper"):
        inf = -h.kHighsInf if key.endswith("lower") else h.kHighsInf
        data[key] = [inf if x is None else finite(x) for x in data[key]]
    model = h.HighsLp()
    model.num_col_, model.num_row_ = len(data["cost"]), len(data["row_lower"])
    model.col_lower_, model.col_upper_ = data["lower"], data["upper"]
    model.row_lower_, model.row_upper_ = data["row_lower"], data["row_upper"]
    model.col_cost_, model.offset_ = data["cost"], data["offset"]
    model.sense_ = {"min": h.ObjSense.kMinimize, "max": h.ObjSense.kMaximize}[data["sense"]]
    model.integrality_ = [{"I": h.HighsVarType.kInteger, "C": h.HighsVarType.kContinuous}[x]
                          for x in data["integer"]]
    a = model.a_matrix_
    a.format_ = h.MatrixFormat.kRowwise
    a.num_col_, a.num_row_ = model.num_col_, model.num_row_
    a.start_, a.index_, a.value_ = data["starts"], data["indices"], data["values"]
else:
    raise ValueError("unknown solver")

solvers = []
if settings["cp_sat"]:
    solvers.append(v.CpSat(build=builds["cp-sat"]["build_id"]))
    solvers.append(v.CpSatGlobal(build=builds["cp-sat"]["build_id"]))
if settings["highs_numeric"]:
    solvers.append(v.HighsMip(build=builds["highs"]["build_id"]))
policy = v.TrustPolicy(native=settings["native"], solvers=solvers,
                       allow_numeric_oracle=settings["highs_numeric"], allow_stronger=True)
with v.Session(policy=policy, state_dir=Path(sys.argv[3])) as session:
    task = session.solvers.freeze(model, backend=backend,
                                  purpose="feasibility" if bound is None else "dual_bound",
                                  bound=bound, options=options)
    result = session.solvers.submit(task, workers=workers, time_limit=seconds,
                                    reuse=settings["reuse"], cp_search=search).result()
    data = result.to_dict()
    public = {k: data[k] for k in ("status", "code", "fact_refs", "fact_hits") if k in data}
    public["facts"] = [{k: u.get(k) for k in ("problem_id", "query_id", "attempt_id", "fact_id",
                                               "solver", "contract", "kind", "bound", "cache",
                                               "solver_run_us", "execution_id")}
                       for u in data.get("uses", [])]
    public["workers"] = workers
    if native and "cp_response" in data:
        response = data["cp_response"]
        public["solver_status"] = response["status"]
        if "proto" in response:
            # Separate, chunked channel for the native response. This is
            # never imported as proof material or used as an attestation.
            Path("response.hex").write_text(response["proto"], encoding="ascii")
            public["response_bytes"] = len(response["proto"])
    Path("public.json").write_text(json.dumps(public))
