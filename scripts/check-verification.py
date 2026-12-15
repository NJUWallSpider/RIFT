"""Offline acceptance for the four upstream single-model examples.

Run with the Python returned by rift solver-env. The input is the operator's
trusted VERIFT test checkout. Production never imports author Python.
"""
import argparse
from fractions import Fraction
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile

import verift as v

ROOT = Path(__file__).resolve().parents[1]
CASES = {"0174": (None, "KERNEL", None),
         "0004": ("326481.142827989826384", "NATIVE", "326481.142827989826384"),
         "0030": ("14708529/10000", "SOLVER", "1471"),
         "highs": ("-17/3", "KERNEL", "-17/3")}


def execute(args, *, env, cwd, passed=True):
    result = subprocess.run(args, capture_output=True, text=True, cwd=cwd, env=env)
    if (result.returncode == 0) != passed:
        raise RuntimeError(f"{args} exited {result.returncode}\n{result.stderr[-2000:]}\n{result.stdout[-900:]}")
    return result


def load(path):
    return json.loads(path.read_bytes())


def prepare(name, examples, out):
    example = examples / name
    create = runpy.run_path(str(example / "proof.py"))
    if name == "highs":
        case = create["build"](create["lp"]())
    else:
        case = create["build"](examples / "inputs" / f"instance_{name}.mps.gz")
    with v.Session(state_dir=out / "author") as session:
        session.prepare(case).export_json(out / "case")
    shutil.copytree(example / "proof", out / "proof", ignore=shutil.ignore_patterns(".*"))
    src = out / "case" / ("source.json" if name == "highs" else "source.mps.gz")
    if name != "highs":
        assert src.read_bytes() == (examples / "inputs" / f"instance_{name}.mps.gz").read_bytes()
    return src


def cp_model(source):
    from ortools.sat.cp_model_pb2 import CpModelProto
    m = v.Model.from_mps(source)
    p = CpModelProto()
    for c in m.columns:
        x = p.variables.add()
        x.domain.extend([1, 1470] if c.kind == "continuous" else [int(c.lower), int(c.upper)])

    def row(terms, lo, hi):
        a = p.constraints.add().linear
        for k, b in terms:
            assert b == int(b)
            a.vars.append(k)
            a.coeffs.append(int(b))
        a.domain.extend([-2**63 if lo == -v.inf else int(lo), 2**63-1 if hi == v.inf else int(hi)])

    for r in m.rows:
        row(r.terms, r.lower, r.upper)
    row(m.objective.terms, -v.inf, 1470)
    return p


def reuse(out, runtime, env, pins, source):
    work = out / "broker"
    work.mkdir()
    model = cp_model(source)
    worker = ROOT / "crates/rift/src/broker/worker.py"
    settings = {"cp_sat": True, "native": True, "highs_numeric": False, "reuse": "authorized"}
    state = work / "state"

    def submit(folder, mode, passed):
        folder.mkdir()
        req = {"format": "rift-solver-v1", "backend": "cp-sat", "model": str(model)}
        (folder / "request.json").write_text(json.dumps(req))
        execute([runtime["python"], "-I", "-B", worker, json.dumps(dict(settings, reuse=mode)),
                 json.dumps(runtime["solvers"]), state], env=env, cwd=folder, passed=passed)
        return load(folder / "public.json") if passed else None

    cold = submit(work / "adaptive", "authorized", True)
    assert cold["status"] == "resolved" and cold["fact_hits"] == 0
    fact = cold["facts"][0]
    assert fact["kind"] == "UNSAT" and fact["solver_run_us"] > 0
    warm = submit(work / "proof", "only", True)
    assert warm["fact_hits"] == 1 and warm["facts"][0]["solver_run_us"] == 0
    proof = work / "proof-edit"
    shutil.copytree(out / "proof", proof)
    with (proof / "Solution.lean").open("a") as f:
        f.write("\n-- Same theorem, new source fingerprint.\n")
    cmd = [runtime["verift"], "--json", "--policy", pins / "policy.json",
           "--expected-inputs", pins / "inputs.json", "--expected-claim", pins / "claim.json",
           "--reuse", "only", "verify", "--case", out / "case/case.json", "--proof-dir", proof]
    execute(cmd + ["--out", "warm.json"], env=dict(env, VERIFT_STATE_DIR=str(state)), cwd=work)
    used = load(work / "warm.json")
    assert used["status"] == "accepted" and not used["cache_hit"]
    assert used["proof_id"] != load(pins / "receipt.json")["proof_id"]
    assert used["fact_hits"] == 1 and used["metrics"]["solver_run_us"] == 0
    assert used["uses"][0]["fact_id"] == fact["fact_id"]
    assert used["transfer"]["requested"]["bound"] == "14708529/10000"
    # The uncut row set is a different and weaker problem. A single cutoff
    # change must not permit the original UNSAT to certify this larger set.
    model.constraints[-1].linear.domain[-1] = 1471
    changed = submit(work / "different", "only", True)
    assert changed["status"] != "resolved" and changed["code"] == "MISSING_FACT", changed
    execute(cmd + ["--out", "empty.json"], env=dict(env, VERIFT_STATE_DIR=str(work / "empty")),
            cwd=work, passed=False)
    assert load(work / "empty.json")["code"] == "MISSING_FACT"
    return {"execution_id": fact["execution_id"], "fact_id": fact["fact_id"],
            "cold_solver_us": fact["solver_run_us"], "warm_solver_us": 0,
            "warm_fact_hits": 1, "changed": "MISSING_FACT", "empty": "MISSING_FACT"}


def check(name, options, runtime, env):
    out = options.out / name
    if options.negative_only:
        src = out / "case" / ("source.json" if name == "highs" else "source.mps.gz")
    else:
        out.mkdir(parents=True)
        src = prepare(name, options.verift / "examples/single", out)
    requested, level, proved = CASES[name]
    target = ["--bound", requested] if requested else ["--infeasible"]
    base = [options.rift, "check-case", src, "--case", out / "case", "--proof", out / "proof"]
    if not options.negative_only:
        execute(base + target + ["--output", "accepted"], env=env, cwd=out)
    pins = out / "accepted/proof/A1"
    r = load(pins / "receipt.json")
    replay = load(out / "accepted/replay/proof/A1/receipt.json")
    assert r["status"] == replay["status"] == "accepted"
    assert r["trust"]["level"] == replay["trust"]["level"] == level
    assert replay["replay"] and not replay["cache_hit"] and replay["evidence_reuse"] == "off"
    assert r["claim"] == replay["claim"]
    if proved is None:
        assert r["claim"]["kind"] == "INFEASIBLE"
    else:
        assert Fraction(r["claim"]["bound"]) == Fraction(proved)
    print(name, level, r["claim"], "replay accepted", flush=True)
    if not (options.negative or options.negative_only):
        return

    def reject(tag, args=target, settings=env):
        assert not (out / tag).exists(), f"test output already exists: {tag}"
        run = execute(base + args + ["--output", tag], env=settings, cwd=out, passed=False)
        assert "rift:" in run.stderr and not (out / tag / "evidence.json").exists(), run.stderr
        print(name, tag, "refused", run.stderr[:160], flush=True)

    def alter(file, transform, tag):
        # Keep frozen inputs immutable, including any hard-linked copies.
        data = file.read_bytes()
        modified = transform(data)
        assert modified != data
        original = out / (tag + ".original")
        file.rename(original)
        try:
            file.write_bytes(modified)
            reject(tag)
        finally:
            original.replace(file)

    if name == "0174":
        # Keep the independently supplied original separate.
        original = out / "original.mps.gz"
        shutil.copyfile(src, original)
        base[2] = original
        alter(src, lambda data: data + b"x", "changed-source")
        alter(out / "case/binding.json", lambda data: data.replace(b"R00000559", b"R00000082", 1),
              "changed-separation")
        alter(out / "proof/Solution.lean", lambda _: b"import Generated.Spec\naxiom fake : False\ntheorem CertifiedRule.goal : Generated.Spec.Contract := False.elim fake\n",
              "extra-axiom")
    elif name == "0004":
        policy = out / "disabled.toml"
        policy.write_text("[verification]\nnative = false\n")
        reject("native-disabled", settings=dict(env, RIFT_CONFIG_FILE=str(policy)))
        reject("stronger-by-one-digit", ["--bound", "326481.142827989826385"])
        def changed_predicate(data):
            value = json.loads(data)
            value["native"] = value["native"].replace("(List.range 42).all test", "false")
            return json.dumps(value).encode()
        alter(out / "case/obligations.json", changed_predicate, "changed-native")
    elif name == "0030":
        print(json.dumps(reuse(out, runtime, env, pins, src)), flush=True)
    else:
        def invalid_multiplier(data):
            value = json.loads(data)
            value["facts"][0]["options"] = {"multipliers": ["0", "0"]}
            return json.dumps(value).encode()
        alter(out / "case/obligations.json", invalid_multiplier, "wrong-multipliers")
        reject("stronger-bound", ["--bound", "-5"])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rift", type=Path, default=ROOT / "target/debug/rift")
    parser.add_argument("--verift", type=Path, default=ROOT.parent / "VERIFT")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--negative", action="store_true")
    parser.add_argument("--negative-only", action="store_true", help="add negative tests to existing successful runs")
    parser.add_argument("cases", nargs="*", default=list(CASES))
    args = parser.parse_args()
    args.rift, args.verift, args.out = (p.resolve() for p in (args.rift, args.verift, args.out))
    runtime = json.loads(subprocess.check_output([args.rift, "solver-env"]))
    assert Path(sys.prefix).resolve() == Path(runtime["python"]).parent.parent.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        env = {**runtime["environment"], "HOME": tmp, "PATH": "/usr/bin:/bin",
               "RIFT_CONFIG_FILE": str(Path(tmp, "settings.toml")),
               "RIFT_DATA_DIR": os.environ["RIFT_DATA_DIR"]}
        for name in args.cases:
            check(name, args, runtime, env)


if __name__ == "__main__":
    main()
