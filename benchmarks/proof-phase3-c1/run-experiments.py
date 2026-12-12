#!/usr/bin/env python3
"""Run standalone C1 controls and leo2 experiments with persistent raw logs."""

import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import time
from uuid import UUID


ROOT = Path(__file__).resolve().parents[2]
INPUTS = Path(__file__).resolve().parent / "runs" / "inputs"
OUTCOMES = {"feasible": 0, "verified": 0, "disproved": 1, "error": 2, "unknown": 3, "cancelled": 130}
PREPARED = ("prepared", 0)
CLI_ERROR = (None, 1)


def json_read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def json_write(path, data):
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def now():
    return datetime.now(timezone.utc).isoformat()


def terminate(process):
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        return process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        return process.wait()


def run_command(directory, argv, outer_seconds):
    directory.mkdir(parents=True, exist_ok=True)
    stdout = directory / "stdout.log"
    stderr = directory / "stderr.log"
    timer = Path("/usr/bin/time")
    time_log = directory / "time.log"
    invoked = argv
    if timer.is_file():
        invoked = [
            str(timer), "-f", "elapsed_s=%e\nmax_rss_kib=%M\nexit_status=%x",
            "-o", str(time_log), *argv,
        ]
    start = time.monotonic()
    started_at = now()
    json_write(directory / "command.json", {
        "argv": argv,
        "invoked_argv": invoked,
        "working_directory": str(ROOT),
        "outer_timeout_seconds": outer_seconds,
        "started_at": started_at,
    })
    exit_code = None
    interrupted = None
    with stdout.open("wb") as out, stderr.open("wb") as err:
        try:
            with subprocess.Popen(
                invoked, cwd=ROOT, stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                start_new_session=True,
            ) as process:
                try:
                    exit_code = process.wait(timeout=outer_seconds)
                except subprocess.TimeoutExpired:
                    interrupted = "outer_timeout"
                    exit_code = terminate(process)
                except KeyboardInterrupt:
                    terminate(process)
                    raise
        except OSError as error:
            interrupted = "launch_error"
            err.write((str(error) + "\n").encode("utf-8"))
    elapsed_ms = round((time.monotonic() - start) * 1000)
    try:
        raw = json_read(stdout)
        result = raw if isinstance(raw, dict) else None
    except (UnicodeError, ValueError):
        result = None
    diagnostic = None if result else stderr.read_text(encoding="utf-8", errors="replace")[-4000:].strip()
    resources = {}
    if time_log.is_file():
        for line in time_log.read_text(encoding="utf-8", errors="replace").splitlines():
            key, delimiter, value = line.partition("=")
            if delimiter and key in {"elapsed_s", "max_rss_kib", "exit_status"}:
                try:
                    resources[key] = float(value) if key == "elapsed_s" else int(value)
                except ValueError:
                    pass
    return {
        "command_file": str(directory / "command.json"),
        "stdout": str(stdout),
        "stderr": str(stderr),
        "time_log": str(time_log) if time_log.is_file() else None,
        "elapsed_ms": elapsed_ms,
        "exit_code": exit_code,
        "interruption": interrupted,
        "resources": resources,
        "result": result,
        "diagnostic": diagnostic,
    }


def classify(record):
    result = record["result"] or {}
    status = result.get("status")
    if record["interruption"]:
        return record["interruption"]
    if status in {"feasible", "verified", "disproved", "prepared", "cancelled"}:
        return status
    detail = (result.get("detail") or record["diagnostic"] or "").lower()
    if "timeout" in detail or "timed out" in detail or "deadline" in detail:
        return "task_timeout"
    if "unsupported" in detail:
        return "unsupported"
    if "no candidate" in detail or "without submitting" in detail:
        return "candidate_missing"
    if "memory" in detail or "too large" in detail or "exceeds" in detail:
        return "resource_limit"
    if result.get("failure_stage") == "certificate_input" or "binding mismatch" in detail:
        return "input_rejected"
    if "kernel" in detail or "elaboration failed" in detail or result.get("failure_stage") == "lean":
        return "lean_rejected"
    if not status:
        return "cli_error"
    return status


def save_record(args, phase, case, record, expected=None, identity=None, objective=None):
    result = record["result"] or {}
    identity_match = None if identity is None or not result else all(
        result.get(key) == value for key, value in identity.items()
    )
    matches = None
    if expected is not None:
        status, code = expected
        matches = (
            record["exit_code"] == code
            and record["interruption"] is None
            and result.get("status") == status
            and identity_match is not False
            and (objective is None or result.get("certified_objective") == objective)
        )
    row = {
        "schema_version": 1,
        "recorded_at": now(),
        "phase": phase,
        "case": case,
        "disposition": classify(record),
        "identity_matches": identity_match,
        "expected": ({"status": expected[0], "exit_code": expected[1]} if expected else None),
        "matches_expected": matches,
        **record,
    }
    with (args.output / "results.jsonl").open("a", encoding="utf-8") as out:
        out.write(json.dumps(row, ensure_ascii=False) + "\n")
    print(
        f"{phase} {case}: {row['disposition']}"
        + (f" ({'matched' if matches else 'mismatch'})" if expected is not None else ""),
        flush=True,
    )
    return row


def proof_command(args, *parts):
    prefix = [str(args.rift), "proof", "--task-seconds", str(args.task_seconds)]
    if args.proof_project:
        prefix += ["--proof-project", str(args.proof_project)]
    return prefix + [str(part) for part in parts]


def run_witness(args, phase, name, directory, task, certificate, expected, *, feasible=False,
                archived_identity=None, objective=None):
    argv = proof_command(args, "witness", task, certificate, "--output", directory / "proof-archive")
    if feasible:
        argv.append("--feasible-only")
    record = run_command(directory, argv, args.outer_seconds)
    record["inputs"] = {
        "task": str(task),
        "task_sha256": sha256(task),
        "witness": str(certificate),
        "witness_sha256": sha256(certificate),
    }
    return save_record(args, phase, name, record, expected, archived_identity, objective)


def task_identity(task):
    return {key: task[key] for key in ("model_hash", "target_hash", "task_id")}


def small_cases(args):
    root = args.output / "small"
    tasks = {}
    model = ROOT / "examples/first.mps"
    for bound in (3, 4, 5):
        directory = root / f"prepare-{bound}"
        command = proof_command(args, "prepare", model, "--bound", bound, "--output", directory / "task")
        record = run_command(directory, command, args.outer_seconds)
        row = save_record(args, "small_setup", f"first-{bound}", record, PREPARED)
        if not row["matches_expected"]:
            return
        tasks[bound] = Path(record["result"]["task_path"])

    def check(name, bound, expected, changes=None, *, feasible=False, absent_model=False):
        directory = root / name
        directory.mkdir()
        task = tasks[bound]
        archived = json_read(task)
        if absent_model:
            task = directory / "task-with-missing-model.json"
            json_write(task, {**archived, "original_model_path": str(directory / "missing.mps")})
        witness = directory / "candidate.json"
        identity = task_identity(archived)
        json_write(witness, {**identity, "objective": "4", "values": ["2", "1"], **(changes or {})})
        run_witness(
            args, "small", name, directory, task, witness, expected,
            feasible=feasible, archived_identity=None if absent_model else identity,
            objective="4" if expected[0] in {"feasible", "disproved"} else None,
        )

    check("strict_counterexample", 5, ("disproved", OUTCOMES["disproved"]))
    check("exact_feasibility", 4, ("feasible", OUTCOMES["feasible"]), feasible=True)
    check("equal_bound", 4, ("unknown", OUTCOMES["unknown"]))
    check("above_bound", 3, ("unknown", OUTCOMES["unknown"]))
    check("wrong_objective", 5, ("unknown", OUTCOMES["unknown"]), {"objective": "3"})
    check("violated_row", 5, ("unknown", OUTCOMES["unknown"]), {"objective": "2", "values": ["2", "0"]})
    check("violated_box", 5, ("unknown", OUTCOMES["unknown"]), {"objective": "3", "values": ["3", "0"]})
    check("invalid_rational", 5, ("error", OUTCOMES["error"]), {"values": ["1/0", "1"]})
    check("dimension_mismatch", 5, ("error", OUTCOMES["error"]), {"values": ["2"]})
    check("wrong_task", 5, ("error", OUTCOMES["error"]), {"task_id": str(UUID(int=0))})
    check("wrong_model", 5, ("error", OUTCOMES["error"]), {"model_hash": "0" * 64})
    check("wrong_target", 5, ("error", OUTCOMES["error"]), {"target_hash": "0" * 64})
    # The generic top-level error has exit 1 and no proof receipt.
    check("absent_model", 5, CLI_ERROR, absent_model=True)


def packed_cases(args):
    root = args.output / "packed"
    root.mkdir()
    model = root / "model.mps"
    columns = 2051
    model.write_text(
        "NAME PACKED\nROWS\n N COST\n G DEMAND\nCOLUMNS\n"
        " X0000 COST 1 DEMAND 1\n"
        + "".join(f" X{i:04} DEMAND 1\n" for i in range(1, columns))
        + "RHS\n RHS1 DEMAND 1\nENDATA\n",
        encoding="ascii",
    )
    directory = root / "prepare"
    argv = proof_command(args, "prepare", model, "--bound", 2, "--output", directory / "task")
    record = run_command(directory, argv, args.outer_seconds)
    prepared = save_record(args, "packed_setup", "packed-2051", record, PREPARED)
    if not prepared["matches_expected"]:
        return
    task = Path(record["result"]["task_path"])
    identity = task_identity(json_read(task))
    for name, first, status in (
        ("dense_row_satisfied", "1", "disproved"),
        ("dense_row_violated", "0", "unknown"),
    ):
        directory = root / name
        directory.mkdir()
        certificate = directory / "candidate.json"
        json_write(certificate, {**identity, "objective": first, "values": [first] + ["0"] * (columns - 1)})
        run_witness(
            args, "packed", name, directory, task, certificate, (status, OUTCOMES[status]),
            archived_identity=identity, objective=first if status == "disproved" else None,
        )


def leo2_case(args, phase):
    directory = args.output / phase
    task = (args.inputs / f"leo2-task-{phase}.json").resolve(strict=True)
    archived = json_read(task)
    identity = task_identity(archived)
    if phase == "e1":
        certificate = (args.inputs / "leo2-known-witness.json").resolve(strict=True)
        run_witness(
            args, phase, "leo2-claim310", directory, task, certificate,
            ("disproved", OUTCOMES["disproved"]), archived_identity=identity,
            objective=json_read(certificate)["objective"],
        )
        return

    command = proof_command(args, "run-task", task, "--output", directory / "proof-archive")
    record = run_command(directory, command, args.outer_seconds)
    record["inputs"] = {
        "task": str(task),
        "task_sha256": sha256(task),
        "evidence_sha256": sha256(Path(archived["archived_evidence_path"])),
        "adaptive_transcript_sha256": sha256(Path(archived["adaptive_transcript"])),
        "supplied_witness": phase == "e2",
    }
    save_record(args, phase, "leo2-claim310", record, identity=identity)


def summary(output, binary, initial_hash):
    rows = [json.loads(line) for line in (output / "results.jsonl").read_text(encoding="utf-8").splitlines()]
    by_phase = {}
    for row in rows:
        by_phase.setdefault(row["phase"], Counter())[row["disposition"]] += 1
    failed_controls = [
        f"{row['phase']}:{row['case']}" for row in rows if row["matches_expected"] is False
    ]
    identity_mismatches = [
        f"{row['phase']}:{row['case']}" for row in rows if row["identity_matches"] is False
    ]
    report = {
        "record_count": len(rows),
        "outcomes_by_phase": by_phase,
        "failed_controls": failed_controls,
        "identity_mismatches": identity_mismatches,
        "rift_binary_unchanged": binary.is_file() and sha256(binary) == initial_hash,
        "results": str(output / "results.jsonl"),
    }
    json_write(output / "summary.json", report)
    print(json.dumps(report, ensure_ascii=False), flush=True)
    return bool(failed_controls or identity_mismatches or not report["rift_binary_unchanged"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rift", default="rift", help="RIFT executable")
    parser.add_argument("--proof-project", type=Path)
    parser.add_argument("--inputs", type=Path, default=INPUTS)
    parser.add_argument("--output", type=Path, required=True, help="new persistent run directory")
    parser.add_argument("--stage", action="append", choices=("small", "packed", "e1", "e2", "e3"))
    parser.add_argument("--task-seconds", type=int, default=180)
    parser.add_argument("--outer-seconds", type=int)
    args = parser.parse_args()
    executable = shutil.which(args.rift)
    if not executable:
        parser.error(f"RIFT binary is not executable: {args.rift}")
    args.rift = Path(executable).resolve()
    args.proof_project = args.proof_project.resolve(strict=True) if args.proof_project else None
    args.inputs = args.inputs.resolve()
    args.output = args.output.resolve()
    if args.outer_seconds is None:
        args.outer_seconds = args.task_seconds + 60
    if args.task_seconds < 1 or args.outer_seconds < 1:
        parser.error("task and command deadlines must be positive")
    if any(args.output.is_relative_to(Path(path).resolve()) for path in ("/tmp", "/var/tmp")):
        parser.error("results require a persistent output, outside /tmp and /var/tmp")
    stages = list(dict.fromkeys(args.stage or ["small", "e1"]))
    args.output.mkdir(parents=True)
    version = run_command(args.output / "version", [str(args.rift), "--version"], 15)
    version_text = Path(version["stdout"]).read_text(encoding="utf-8", errors="replace").strip()
    binary_sha256 = sha256(args.rift)
    json_write(args.output / "run.json", {
        "started_at": now(),
        "stages": stages,
        "task_seconds": args.task_seconds,
        "outer_seconds": args.outer_seconds,
        "inputs": str(args.inputs),
        "rift_binary": str(args.rift),
        "rift_version": version_text,
        "rift_binary_sha256": binary_sha256,
        "lean_project": str(args.proof_project) if args.proof_project else os.environ.get("RIFT_PROOF_PROJECT"),
    })
    for stage in stages:
        if stage == "small":
            small_cases(args)
        elif stage == "packed":
            packed_cases(args)
        else:
            leo2_case(args, stage)
    return int(summary(args.output, args.rift, binary_sha256))


if __name__ == "__main__":
    raise SystemExit(main())
