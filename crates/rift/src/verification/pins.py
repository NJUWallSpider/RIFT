"""Executed with -I by the host. Inputs are frozen by RIFT, never author code."""
import json
import sys
from fractions import Fraction
from pathlib import Path

import verift as v


def require(condition, name):
    if not condition:
        raise ValueError(f"model import mismatch: {name}")


def check_model(m, wire):
    require(m.sense == {"minimize": "min", "maximize": "max"}[wire["sense"]], "sense")
    require(m.objective.constant == Fraction(wire["objective_offset"]), "objective offset")
    costs = dict(m.objective.terms)
    names = {c.name: c for c in m.columns}
    require(len(names) == len(wire["columns"]) == len(m.columns), "column count")
    ordered = []

    def bounds(item, record):
        for side, infinity in (("lower", -v.inf), ("upper", v.inf)):
            val = record[side]
            require(getattr(item, side) == (infinity if val is None else Fraction(val)),
                    (item.name, side))

    for record, cost in zip(wire["columns"], wire["objective"], strict=True):
        c = names.pop(record["name"])
        ordered.append(c.index)
        bounds(c, record)
        require(c.kind == record["kind"], c.name)
        require(costs.get(c.index, 0) == Fraction(cost), ("objective", c.name))
    rows = {r.name: r for r in m.rows}
    require(len(rows) == len(wire["rows"]) == len(m.rows), "row count")
    a = wire["matrix"]
    for i, record in enumerate(wire["rows"]):
        r = rows.pop(record["name"])
        bounds(r, record)
        terms = {}
        for j in range(a["offsets"][i], a["offsets"][i+1]):
            k = ordered[a["indices"][j]]
            terms[k] = terms.get(k, 0) + Fraction(a["values"][j])
        require(dict(r.terms) == {k: x for k, x in terms.items() if x}, r.name)


def unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate JSON key")
    return result


src, request, options, builds, snapshot = sys.argv[1:]
options, builds = json.loads(options), json.loads(builds)
require(v.__version__ == "0.3.0" and v._native.BUILD_ID == builds["adapter"], "engine")
if snapshot:
    base = Path(snapshot, "case")
    case = json.loads((base/"case.json").read_bytes(), object_pairs_hook=unique)
    require(case["format"] == "verift-case-v3" and "target" not in case,
            "single source required")
    for key in ("binding", "schema", "parameters", "obligations"):
        require(case.get(key) == key + ".json", key)
        json.loads((base / case[key]).read_bytes(), object_pairs_hook=unique)
    path = case["source"]["path"]
    require(path in ("source.mps", "source.mps.gz", "source.json"), "source path")
    if path == "source.json":
        require(src.endswith(".json"), "MPS source expected")
        json.loads((base/path).read_bytes(), object_pairs_hook=unique)
    from hashlib import file_digest
    with open(src, "rb") as original, open(base/path, "rb") as supplied:
        require(file_digest(original, "sha256").digest() == file_digest(supplied, "sha256").digest(),
                "raw source bytes")
if src.endswith(".json"):
    # Standalone exact-LP integration fixture only. Solve always pins an MPS.
    model = v.Model.from_json(Path(src))
else:
    model = v.Model.from_mps(Path(src))
    check_model(model, json.load(sys.stdin))
solvers = []
if options["cp_sat"]:
    solvers.append(v.CpSat(build=builds["cp-sat"]["build_id"]))
    solvers.append(v.CpSatGlobal(build=builds["cp-sat"]["build_id"]))
if options["highs_numeric"]:
    solvers.append(v.HighsMip(build=builds["highs"]["build_id"]))
policy = v.TrustPolicy(native=options["native"], solvers=solvers,
                       allow_numeric_oracle=options["highs_numeric"], allow_stronger=True)
claim = v.Claim.infeasible() if request == "INFEASIBLE" else v.Claim.dual_bound(request)
for name, obj in (("inputs", v.ExpectedInputs(model).to_dict()),
                  ("claim", claim.wire()), ("policy", policy.to_dict())):
    with open(name + ".json", "x") as f:
        json.dump(obj, f, sort_keys=True)
