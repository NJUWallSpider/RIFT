"""Run in Agent 2's sandbox. Recompile expand(S) and compare exact sparse models."""
from fractions import Fraction
from functools import lru_cache
from pathlib import Path
import os
import shutil
import subprocess
import sys

tools = Path(__file__).resolve().parent
number = lru_cache(maxsize=100000)(Fraction)


def read(path):
    objective, columns, rows = None, {}, {}
    with path.open() as data:
        for line in data:
            tag, *fields = line.rstrip("\n").split("\t")
            if tag == "O" and objective is None:
                minimize, offset = fields
                objective = minimize, number(offset)
            elif tag == "C":
                name, integer, lo, hi, cost = fields
                if name in columns:
                    raise ValueError(f"duplicate column {name}")
                columns[name] = integer, bound(lo), bound(hi), number(cost)
            elif tag == "R":
                name, op, rhs, *terms = fields
                if name in rows or len(terms) % 2:
                    raise ValueError(f"duplicate or malformed row {name}")
                entries = {}
                for col, val in zip(terms[::2], terms[1::2]):
                    if col in entries or not number(val):
                        raise ValueError(f"duplicate or zero entry {name}, {col}")
                    entries[col] = number(val)
                rows[name] = op, number(rhs), entries
            else:
                raise ValueError(f"unexpected record {tag}")
    return objective, columns, rows


def bound(value):
    return None if value == "inf" else number(value)


def compare(original, expanded):
    goal, cols, rows = read(original)
    result, variables, constraints = read(expanded)
    if goal != result:
        raise ValueError(f"objective (minimize, offset) MPS={goal}, Lean={result}")
    for kind, expected, actual in (("column", cols, variables), ("row", rows, constraints)):
        for key in expected.keys() ^ actual.keys():
            raise ValueError(f"{'missing' if key in expected else 'extra'} {kind} {key}")
    for col, ref in cols.items():
        if ref != variables[col]:
            raise ValueError(f"column {col} (integer, lower, upper, cost) MPS={ref}, Lean={variables[col]}")
    for name, (op, rhs, terms) in rows.items():
        rel, value, got = constraints[name]
        if (op, rhs) != (rel, value):
            raise ValueError(f"row {name} MPS={op} {rhs}, Lean={rel} {value}")
        if terms != got:
            for col in terms.keys() | got.keys():
                if terms.get(col) != got.get(col):
                    raise ValueError(f"row {name}, column {col} MPS={terms.get(col, 0)}, Lean={got.get(col, 0)}")
    return f"{len(cols)} columns, {len(rows)} rows, {sum(len(t) for _, _, t in rows.values())} coefficients"


def check(n):
    work = Path("tmp") / f"expand-{n}"
    work.mkdir(exist_ok=False)
    files = []
    for raw in Path("expand.files").read_text().splitlines():
        name = raw.strip().removeprefix("./")
        if not name:
            continue
        source = Path(name)
        if (source.name != name or not source.is_file() or source.is_symlink()
                or source.suffix in (".olean", ".so", ".dylib", ".gz", ".mps")
                or name in ("Dump.lean", "expanded.tsv", "expand.files")):
            raise ValueError(f"check expand.files entry {name!r}")
        files.append(name)
        shutil.copyfile(source, work / name)
    if "Expand.lean" not in files:
        raise ValueError("missing Expand.lean in expand.files")
    shutil.copyfile(tools / "Dump.lean", work / "Dump.lean")
    os.chdir(work)
    with open("execution.log", "w") as log:
        def lean(*args):
            subprocess.run(["lean", "-s", "131072", *args], check=True,
                           stdout=log, stderr=subprocess.STDOUT)
        try:
            for f in files:
                if f.endswith(".lean"):
                    lean("-o", f[:-5] + ".olean", f)
            lean("--run", "Dump.lean")
        except subprocess.CalledProcessError:
            print(Path("execution.log").read_text(errors="replace")[-1800:])
            raise
    return compare(tools / "original.tsv", Path("expanded.tsv"))


if __name__ == "__main__":
    try:
        print("PASS.", check(int(sys.argv[1])))
    except Exception as error:
        print("FAIL.", str(error)[:1000])
        sys.exit(1)
