# /// script
# requires-python = ">=3.10"
# dependencies = ["jsonschema==4.25.1"]
# ///
"""Exercise the result schemas against native serialization, JSONL, and history."""
import argparse
import copy
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ROOT / "examples"
SOL = "artifacts/solutions/best.sol"
MODEL = "NAME Test\nROWS\n N objective\n G row\nCOLUMNS\n x objective 1 row 1\nRHS\n r row 4\nENDATA\n"


def validators():
    docs = {v: json.loads((ROOT / f"schemas/result-v{v}.json").read_bytes()) for v in (3, 4)}
    for doc in docs.values():
        Draft202012Validator.check_schema(doc)
    # Keep both distributable schemas self-contained. Only the mode changes.
    solo = copy.deepcopy(docs[3])
    solo["$id"] = "urn:rift:result:4"
    solo["title"] = "RIFT Adaptive-only solve result"
    solo["required"].insert(1, "no_verify")
    solo["properties"]["schema_version"]["const"] = 4
    solo["properties"]["baseline"] = {"const": {
        "status": "disabled", "backend": None, "primal_bound": None, "dual_bound": None,
        "native_exit": None, "native_status": None,
    }}
    solo["$defs"]["source"]["enum"].remove("baseline")
    solo["$defs"]["trust"]["enum"].remove("solver_reported")
    assert docs[4] == solo, "result schemas have diverged"
    return {v: Draft202012Validator(doc, format_checker=FormatChecker()) for v, doc in docs.items()}


def batch(path):
    args = [sys.executable, EXAMPLES / "read-results.py", "--target-gap", "0.0001", path]
    return json.loads(subprocess.check_output(args))


def examples(checks):
    cases = {"timeout-no-solution": False, "timeout-with-solution": True, "timeout-unproved-gap": True}
    for case, feasible in cases.items():
        path = EXAMPLES / "results" / f"{case}.json"
        data = json.loads(path.read_bytes())
        checks[3].validate(data)
        row = batch(path)
        assert row["status"] == "time_limit" and not row["target_met"]
        assert row["checked_solution"] == feasible
        assert row["objective"] == (4 if feasible else None)
        if case == "timeout-unproved-gap":
            assert data["relative_gap"] == 0 and data["dual_trust"] == "agent_reported"
            assert row["gap"] is None
    print("Three v3 examples distinguish checked candidates from unproved gap closure")


def exercise(binary_dir, checks, solo, comparison, fmt):
    with tempfile.TemporaryDirectory(prefix="rift-contract-") as temp:
        root = Path(temp)
        model = root / "input with spaces.mps"
        model.write_text(MODEL)
        (root / "rift-worker-highs").symlink_to(binary_dir / "rift-test-worker")
        cli = binary_dir / "rift"
        env = {k: v for k, v in os.environ.items() if not k.startswith("RIFT_")}
        env.update({
            "RIFT_DATA_DIR": temp, "RIFT_CONFIG_FILE": str(root / "config.toml"),
            "RIFT_WORKER_DIR": temp, "RIFT_TEST_FIXTURES": "1",
            "RIFT_CODEX_PATH": str(binary_dir / "rift-test-codex"),
            "RIFT_TEST_SCENARIO": "limit" if comparison else "",
            "RIFT_TEST_CODEX_SCENARIO": "direct_bound" if comparison else "await_stop",
            "RIFT_MATHLIB_POSTFETCH": "0",
        })
        if "RIFT_SOLCHECKER_PATH" in os.environ:
            env["RIFT_SOLCHECKER_PATH"] = os.environ["RIFT_SOLCHECKER_PATH"]

        def run(*args):
            return subprocess.check_output([cli, *args], cwd=root, env=env, stdin=subprocess.DEVNULL, timeout=45)

        flags = ["--no-baseline"] if solo else []
        if comparison:
            flags.append("--no-verify")
        if solo and not comparison:
            # Exercise v4 with proof checking but no remote calls or Lean installation.
            env["RIFT_TEST_CODEX_SCENARIO"] = "blocked_again"
        version = 4 if solo else 3
        out = run("solve", model, "--no-observer", "--no-tui", "--format", fmt, "--time-limit", "12",
                  "--output", "export.json", *flags)
        if fmt == "jsonl":
            events = [json.loads(line) for line in out.splitlines()]
            terminal = [e for e in events if e["type"] == "session_finished"]
            assert terminal == [events[-1]]
            data = terminal[0]["result"]
            assert terminal[0]["status"] == data["status"] == data["termination"]["reason"]
            assert all(e["session_id"] == data["session_id"] for e in events if "session_id" in e)
        else:
            data = json.loads(out)
        checks[version].validate(data)
        assert not checks[7 - version].is_valid(data)
        directory = root / "runs" / data["session_id"]
        manifest = json.loads((directory / "manifest.json").read_bytes())
        result = directory / "result.json"
        assert data == json.loads(result.read_bytes()) == json.loads((root / "export.json").read_bytes())
        assert run("runs", "show", data["session_id"], "--format", "json") == result.read_bytes()
        assert data["session_id"] == manifest["session_id"]
        assert data["model_id"] == manifest["controller"]["model_id"]
        assert data["no_verify"] == comparison == manifest["controller"]["no_verify"]
        assert manifest["schema_version"] == version
        assert (manifest["baseline"] is None) == solo
        assert manifest["controller"].get("no_baseline", False) == solo
        summary = batch(result)
        assert summary["target_met"] == (not comparison and not solo)
        if comparison or not solo:
            assert data["solution_artifact"] == SOL and summary["objective"] == 4
            assert data["termination"]["trust"] == ("agent_reported" if comparison else "solver_reported")
            assert json.loads(run("verify", model, "--run", data["session_id"]))["accepted"]
        if solo:
            bad = copy.deepcopy(data)
            bad["baseline"]["status"] = "cancelled"
            assert not checks[4].is_valid(bad)
            bad = copy.deepcopy(data)
            bad["primal_source"] = "baseline"
            assert not checks[4].is_valid(bad)
        print(f"v{version} {fmt} no_verify={comparison} · saved, exported and reloaded")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path, help="Cargo debug directory after cargo test --all-features")
    args = parser.parse_args()
    checks = validators()
    examples(checks)
    for solo, comparison in [(False, False), (False, True), (True, True), (True, False)]:
        for fmt in ("json", "jsonl"):
            exercise(args.binaries.resolve(), checks, solo, comparison, fmt)
