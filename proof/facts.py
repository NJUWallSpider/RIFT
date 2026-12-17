"""Data-only solver facts shared by the session worker and standalone verifier."""
import hashlib
import json
import math
import os
import re
from fractions import Fraction
from tempfile import NamedTemporaryFile

VERSIONS = {"cp-sat": "ortools==9.15.6755", "highs": "highspy==1.16.0"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def fact_ids(source):
    """Only read the import preamble. Lean parses the original file unchanged."""
    if "rift_fact" not in source:
        return []
    ids = []
    comment = re.compile(r"/-|--")
    nested = re.compile(r"/-|-/")
    depth = 0
    for number, line in enumerate(source.splitlines(), 1):
        # Comments may span lines and nest. Stop before any proof terms or strings.
        parts = []
        pos = 0
        while mark := (nested if depth else comment).search(line, pos):
            if not depth:
                parts.append(line[pos:mark.start()])
                if mark[0] == "--":
                    break
            depth += 1 if mark[0] == "/-" else -1
            pos = mark.end()
        else:
            if not depth:
                parts.append(line[pos:])
        text = " ".join(parts).strip()
        if not text or re.match(r"(?:public\s+)?(?:meta\s+)?import\s", text):
            continue
        if not re.match(r"rift_fact\b", text):
            break
        match = re.fullmatch(r'rift_fact\s+"([0-9a-f]{64})"', text)
        require(match, f'Solution.lean:{number}: expected rift_fact "<64 lowercase hex digits>"')
        fid = match[1]
        require(fid not in ids, f"Solution.lean:{number}: duplicate rift_fact {fid}")
        require(len(ids) < 64, "at most 64 rift_fact declarations")
        ids.append(fid)
    return ids


def encode(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def digest(obj):
    return hashlib.sha256(encode(obj)).hexdigest()


def identity(fact):
    return digest({k: fact[k] for k in ("backend", "model", "kind", "value", "solver")})


def publish(directory, fact):
    data = encode(fact)
    require(len(data) <= 64 << 20, "oversized solver fact")
    with NamedTemporaryFile(dir=directory, delete=False) as f:
        f.write(data)
    os.replace(f.name, directory / (fact["fact_id"] + ".json"))
    if fact["kind"] == "bound":
        index = directory / "bounds" / digest(fact["model"])
        index.mkdir(parents=True, exist_ok=True)
        (index / fact["fact_id"]).touch()


def lookup(directory, wanted):
    """Only host-published records count. A digest alone grants no authority."""
    validate(wanted)
    direct = directory / (wanted["fact_id"] + ".json")
    if direct.is_file():
        require(direct.read_bytes() == encode(wanted), "altered fact")
        return wanted
    if wanted["kind"] == "bound":
        for entry in (directory / "bounds" / digest(wanted["model"])).glob("*"):
            candidate = json.loads((directory / (entry.name + ".json")).read_bytes())
            validate(candidate)
            if supports(candidate, wanted):
                return candidate
    return None


def validate(fact):
    require(set(fact) == {"backend", "model", "kind", "value", "solver", "fact_id"},
            "invalid solver fact fields")
    backend = fact["backend"]
    require(fact["solver"] == VERSIONS[backend] and identity(fact) == fact["fact_id"],
            "solver fact digest or version mismatch")
    require((fact["kind"] == "infeasible" and fact["value"] is None) or
            (backend == "highs" and fact["kind"] == "bound" and
             type(fact["value"]) is float and math.isfinite(fact["value"])), "invalid conclusion")


def supports(actual, wanted):
    if any(encode(actual[k]) != encode(wanted[k]) for k in ("solver", "backend", "kind", "model")):
        return False
    if wanted["kind"] == "infeasible":
        return True
    a, b = actual["value"], wanted["value"]
    return a <= b if actual["model"]["maximize"] else a >= b


def receipt(fact, hit):
    return dict(fact_id=fact["fact_id"], sha256=digest(fact["model"]),
                solver=fact["solver"], kind=fact["kind"], value=fact["value"], cache_hit=hit)


def rat(x):
    require(type(x) in (int, float) and math.isfinite(x), "expected finite coefficient")
    q = Fraction(x)
    if q.denominator == 1:
        return f"({q.numerator} : Rat)"
    return f"(({q.numerator} : Rat) / {q.denominator})"


def array(values):
    return "#[" + ",".join(values) + "]"


def linear(m):
    def lim(v):
        return "none" if v is None else "some " + rat(v)

    def terms(pairs):
        return array(f"({int(i)},{rat(a)})" for i, a in pairs)

    cols = array(f'⟨"", {str(bool(i)).lower()}, {lim(lo)}, {lim(hi)}⟩'
                 for i, lo, hi, _ in m["cols"])
    rows = array(f'⟨"", {terms(ts)}, {lim(lo)}, {lim(hi)}⟩' for lo, hi, ts in m["rows"])
    obj = terms((i, c[3]) for i, c in enumerate(m["cols"]) if c[3])
    return f'⟨{str(bool(m["maximize"])).lower()}, {cols}, {rows}, {obj}, {rat(m["offset"])}⟩'


def cp_program(m):
    # Emit only integers and fixed constructors. Interval indices refer to the
    # original constraint array, including its non-interval entries.
    def ints(xs):
        return array(str(int(v)) for v in xs)

    def expr(x):
        return f'⟨{ints(x.get("vars", []))},{ints(x.get("coeffs", []))},{int(x.get("offset", 0))}⟩'

    def row(r):
        guards = ints(r.get("enforcement_literal", []))
        (kind,) = set(r) - {"enforcement_literal"}
        e = r[kind]
        if kind == "linear":
            body = f'.linear {expr(e)} {ints(e["domain"])}'
        elif kind in ("bool_or", "bool_and", "exactly_one", "at_most_one"):
            body = f'.{kind} {ints(e.get("literals", []))}'
        elif kind == "interval":
            body = ".interval " + " ".join(expr(e[k]) for k in ("start", "size", "end"))
        elif kind == "no_overlap":
            body = ".noOverlap " + ints(e.get("intervals", []))
        elif kind == "no_overlap_2d":
            body = ".noOverlap2D " + ints(e.get("x_intervals", [])) + " " + ints(e.get("y_intervals", []))
        elif kind == "all_diff":
            body = ".allDifferent " + array(map(expr, e.get("exprs", [])))
        elif kind == "cumulative":
            body = (".cumulative " + expr(e["capacity"]) + " " + ints(e.get("intervals", []))
                    + " " + array(map(expr, e.get("demands", []))))
        else:
            raise ValueError("unsupported CP constraint")
        return f"⟨{guards},{body}⟩"

    domains = array(ints(v["domain"]) for v in m.get("variables", []))
    return f'⟨{domains}, {array(map(row, m.get("constraints", [])))}⟩'


def premise(i, fact):
    validate(fact)
    name = f"aux{i}"
    if fact["backend"] == "cp-sat":
        return (f'def {name} : Rift.CP.Model := {cp_program(fact["model"])}',
                f"Rift.CP.infeasible {name}")
    goal = "infeasible" if fact["kind"] == "infeasible" else "bound " + rat(fact["value"])
    return f'def {name} : Rift.MPS := {linear(fact["model"])}', f"{name}.{goal}"
