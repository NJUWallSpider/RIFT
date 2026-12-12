#!/usr/bin/env python3
"""Reproduce Proof Agent benchmark runs and append one JSONL row per claim."""

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import uuid

from summarize import write_summary


HERE = Path(__file__).resolve().parent
PREPARE_SUCCESS = "prepared"
FINAL = {"verified", "disproved", "unknown", "error", "cancelled"}
INPUT_REJECTIONS = {"unsupported", "invalid"}


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def read_events(path):
    with path.open(encoding="utf-8") as stream:
        return [json.loads(line) for line in stream if line.strip()]


def resolve(base, value):
    return (base / value).resolve() if value else None


def millis(start):
    return round((time.monotonic() - start) * 1000)


def classify(reason, support):
    if support in INPUT_REJECTIONS:
        return "model_conversion"
    text = (reason or "").lower()
    if "evidence" in text or "transcript" in text or "workspace" in text:
        return "input_evidence"
    if "kernel" in text or "disallowed axiom" in text or "trusted" in text:
        return "verification_rejected"
    if "timeout" in text or "timed out" in text or "deadline" in text:
        return "lean_timeout" if "lean" in text else "task_timeout"
    if "elaboration" in text or "lean term" in text or "lean failed" in text:
        return "lean_formalization"
    if "no candidate" in text or "without" in text and "proof" in text:
        return "no_candidate"
    if any(value in text for value in ("auth", "not found", "no such file", "sandbox", "codex", "lake env")):
        return "environment_or_agent"
    return "unattributed" if reason else None


def row_for(args, case, suite, evidence_kind):
    return {
        "schema_version": 1,
        "experiment_id": args.experiment_id,
        "recorded_at": datetime.now(timezone.utc).isoformat(),
        "suite": suite,
        "instance_id": case["instance_id"],
        "claim_id": case.get("claim_id"),
        "claim_kind": case.get("claim_kind", "dual_bound"),
        "bound": case.get("bound"),
        "objective_sense": case.get("objective_sense"),
        "reasoning_style": case.get("reasoning_style"),
        "reference_optimum": case.get("reference_optimum"),
        "mathematical_proof_category": case.get("mathematical_proof_category", "unclassified"),
        "expected_verdict": case.get("expected_verdict"),
        "model_hash": case.get("model_hash"),
        "target_hash": None,
        "proof_hash": None,
        "execution_task_id": None,
        "source_session_id": case.get("source_session_id"),
        "verdict": "not_run",
        "attempted": False,
        "proof_generation_ms": None,
        "lean_verification_ms": None,
        "total_task_ms": None,
        "benchmark_wall_ms": None,
        "token_usage": None,
        "failure_reason": None,
        "failure_category": None,
        "exact_semantics_support": case.get("exact_semantics_support", "unconfirmed"),
        "verified_counterexample": False,
        "independent_counterexample": case.get("independent_counterexample"),
        "matches_expected": None,
        "provenance": {
            "adaptive_agent": "historical" if evidence_kind.startswith("historical") else "none",
            "proof_agent": "none" if suite == "A" else "codex",
            "worker": "none",
            "solver": "none",
            "verifier": "independent_lean",
            "evidence": evidence_kind,
            "source": case.get("source"),
            "artifact_fidelity": case.get("artifact_fidelity"),
        },
        "artifacts": {},
    }


def check_expected(row):
    expected = row["expected_verdict"]
    if expected is not None and row["attempted"]:
        if expected in INPUT_REJECTIONS:
            row["matches_expected"] = row["exact_semantics_support"] == expected
        else:
            row["matches_expected"] = row["verdict"] == expected
    row["verified_counterexample"] = row["verdict"] == "disproved"
    if row["verdict"] not in {"verified", "disproved"}:
        row["failure_category"] = row.get("failure_category") or classify(
            row["failure_reason"], row["exact_semantics_support"]
        )
    return row


def update_from_rift(row, result):
    fields = {
        "model_hash": "model_hash",
        "target_hash": "target_hash",
        "proof_hash": "proof_hash",
        "execution_task_id": "task_id",
        "proof_generation_ms": "generation_ms",
        "total_task_ms": "task_ms",
        "token_usage": "token_usage",
        "failure_reason": "detail",
    }
    for key, source in fields.items():
        if result.get(source) is not None:
            row[key] = result[source]
    if result.get("proof_hash") or result.get("verification_ms"):
        row["lean_verification_ms"] = result.get("verification_ms")
    status = result.get("status")
    if status in FINAL:
        row["verdict"] = status
    if result.get("exact_semantics_support"):
        row["exact_semantics_support"] = result["exact_semantics_support"]
    elif row["target_hash"]:
        row["exact_semantics_support"] = "supported"
    elif "unsupported exact MPS model" in (row["failure_reason"] or ""):
        row["exact_semantics_support"] = "unsupported"


def capture(args, directory, stage, command, timeout):
    start = time.monotonic()
    code = None
    error = None
    stdout = directory / f"{stage}.stdout"
    stderr = directory / f"{stage}.stderr"
    with stdout.open("w", encoding="utf-8") as out, stderr.open("w", encoding="utf-8") as err:
        try:
            with subprocess.Popen([args.rift, *map(str, command)], stdout=out, stderr=err,
                                  stdin=subprocess.DEVNULL) as child:
                try:
                    code = child.wait(timeout=timeout)
                except subprocess.TimeoutExpired:
                    error = f"Benchmark subprocess timed out after {timeout}s"
                    child.terminate()
                    try:
                        code = child.wait(timeout=15)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        code = child.wait()
        except OSError as exc:
            error = str(exc)
    result = {}
    try:
        payload = read_json(stdout)
        if isinstance(payload, dict):
            result = payload
    except (json.JSONDecodeError, UnicodeError):
        pass
    if not result:
        detail = error or stderr.read_text(encoding="utf-8", errors="replace").strip()
        result = {
            "status": "unknown" if error and "timed out" in error else "error",
            "detail": detail[-3000:] if detail else f"RIFT produced no result JSON (exit {code})",
        }
    return result, millis(start), code


def proof_args(args, subcommand, values):
    command = ["proof", subcommand, *values]
    if args.project:
        command.extend(["--proof-project", args.project])
    if args.task_seconds:
        command.extend(["--task-seconds", args.task_seconds])
    return command


def make_artifact_dir(args, instance_id, claim_id):
    name = re.sub(r"[^A-Za-z0-9_.-]+", "-", f"{instance_id}-{claim_id}")[:100]
    return Path(tempfile.mkdtemp(prefix=f"{name}-", dir=args.artifacts))


def deterministic(args, case):
    row = row_for(args, case, "A", "synthetic_fixture")
    folder = make_artifact_dir(args, row["instance_id"], row["claim_id"])
    row["artifacts"]["directory"] = str(folder)
    row["attempted"] = True
    start = time.monotonic()
    prepared, _, code = capture(args, folder, "prepare", proof_args(args, "prepare", [
        case["model"], "--bound", case["bound"], "--output", folder / "task",
    ]), args.timeout_seconds)
    update_from_rift(row, prepared)
    row["cli_exit_code"] = code
    if prepared.get("status") == PREPARE_SUCCESS:
        row["proof_generation_ms"] = 0
        row["exact_semantics_support"] = "supported"
        row["artifacts"]["prepared_task"] = prepared.get("task_path")
        if case.get("candidate") and case["candidate"].is_file():
            checked, _, code = capture(args, folder, "verify", proof_args(args, "verify", [
                prepared["task_path"], case["candidate"],
            ]), args.timeout_seconds)
            update_from_rift(row, checked)
            row["cli_exit_code"] = code
        else:
            row["verdict"] = "error"
            row["failure_reason"] = "Deterministic candidate file is missing"
            row["failure_category"] = "fixture"
    row["benchmark_wall_ms"] = millis(start)
    row["total_task_ms"] = row["total_task_ms"] if row["total_task_ms"] is not None else row["benchmark_wall_ms"]
    return check_expected(row)


def synthetic_inputs(case, folder):
    # Give the agent only the declared evidence file, in a distinct synthetic workspace.
    workspace = folder / "adaptive-workspace"
    workspace.mkdir(mode=0o700)
    content = case["evidence"].read_text(encoding="utf-8")
    evidence = workspace / "evidence.txt"
    evidence.write_text(content, encoding="utf-8")
    transcript = folder / "adaptive-transcript.jsonl"
    record = {"type": "benchmark_fixture", "source": "synthetic evidence", "content": content}
    transcript.write_text(json.dumps(record, ensure_ascii=False) + "\n", encoding="utf-8")
    return workspace, transcript, evidence


def historical_fields(case):
    session = case["session"]
    manifest = read_json(session / "manifest.json")
    events = read_events(session / "events.jsonl")
    event = next((item for item in events if item["id"] == case.get("claim_id")), None)
    claim = event.get("claim", {}) if event else {}
    if not event or event.get("lane") != "adaptive" or claim.get("type") != "dual_bound":
        raise ValueError("Historical event does not contain the selected Adaptive dual bound")
    model = next((session / "input" / name for name in ("model.mps", "model.mps.gz")
                  if (session / "input" / name).is_file()), None)
    evidence = session / "artifacts/evidence" / (claim.get("evidence") or "missing-evidence")
    fields = {
        "bound": claim.get("value"),
        "source_session_id": manifest.get("session_id"),
        "model_hash": manifest.get("controller", {}).get("model_id"),
        "objective_sense": manifest.get("controller", {}).get("objective_sense"),
    }
    files = model, session / "adaptive/workspace", session / "adaptive/transcript.jsonl", evidence
    return fields, files


def complete_inputs(inputs):
    model, workspace, transcript, evidence = inputs
    return (model and model.is_file() and workspace and workspace.is_dir()
            and transcript and transcript.is_file() and transcript.stat().st_size
            and evidence and evidence.is_file() and evidence.stat().st_size)


def run_values(case, folder, inputs):
    model, workspace, transcript, evidence = inputs
    return [model, "--bound", case["bound"], "--adaptive-workspace", workspace,
            "--adaptive-transcript", transcript, "--evidence", evidence, "--output", folder / "proof"]


def codex_notifications(path):
    if not path.is_file():
        return
    with path.open(encoding="utf-8", errors="replace") as stream:
        for line in stream:
            try:
                log = json.loads(line)
            except json.JSONDecodeError:
                continue
            message = log.get("message", log) if isinstance(log, dict) else None
            if isinstance(message, dict) and isinstance(message.get("params"), dict):
                yield message.get("method"), message["params"]


def token_counts(params):
    total = params.get("tokenUsage", {}).get("total", {})
    if "inputTokens" in total and "outputTokens" in total:
        return {"input": total["inputTokens"], "output": total["outputTokens"],
                "cached_input": total.get("cachedInputTokens"),
                "reasoning": total.get("reasoningOutputTokens")}
    return None


def standalone_token_usage(path):
    usage = None
    for method, params in codex_notifications(path):
        if method == "thread/tokenUsage/updated":
            usage = token_counts(params) or usage
    return usage


def single_strict_turn_usage(path):
    started = set()
    completed = set()
    usage = {}
    for method, params in codex_notifications(path):
        thread = params.get("threadId")
        if method == "turn/started":
            started.add((thread, params.get("turn", {}).get("id")))
        elif method == "turn/completed":
            completed.add((thread, params.get("turn", {}).get("id")))
        elif method == "thread/tokenUsage/updated":
            counts = token_counts(params)
            if counts:
                usage[(thread, params.get("turnId"))] = counts
    if len(started) == 1:
        turn = next(iter(started))
        # Only a sole Proof turn can be attributed without differencing thread totals.
        if all(turn) and set(usage) == {turn}:
            return usage[turn], turn in completed
    return None, None


def real_proof(args, case, historical=False):
    mode = ("historical_session" if case.get("session") else "historical_materialized") if historical else "synthetic_fixture"
    suite = "B.historical" if historical else "B.synthetic"
    row = row_for(args, case, suite, mode)
    if historical:
        for key in ("archive_instance_id", "model_state", "canonical_model_hash", "evidence_state",
                    "source_state_counts", "transcript_projection"):
            if key in case:
                row["provenance"][key] = case[key]
        if case.get("model_hash"):
            row["provenance"]["source_model_hash"] = case["model_hash"]
    if case.get("run", True) is False:
        row["failure_reason"] = case.get("reason") or "Inventory marks this task as not scheduled"
        row["failure_category"] = case.get("failure_category")
        if row["failure_category"] is None and historical and row["claim_kind"] != "dual_bound":
            row["failure_category"] = "claim_outside_scope"
        return check_expected(row)
    folder = make_artifact_dir(args, row["instance_id"], row["claim_id"])
    row["artifacts"]["directory"] = str(folder)
    try:
        if historical and case.get("session"):
            fields, inputs = historical_fields(case)
            row.update({key: value for key, value in fields.items() if value is not None})
            values = [case["session"], "--claim-id", case["claim_id"], "--output", folder / "proof"]
            subcommand = "replay"
        else:
            files = tuple(case.get(key) for key in ("adaptive_workspace", "adaptive_transcript", "evidence")) if historical else synthetic_inputs(case, folder)
            inputs = (case.get("model"), *files)
            values = run_values(case, folder, inputs)
            subcommand = "run"
        if not complete_inputs(inputs):
            raise ValueError("Missing model, workspace, nonempty Adaptive transcript, or supporting evidence")
    except (ValueError, OSError, KeyError) as exc:
        row["failure_reason"] = str(exc)
        row["failure_category"] = "input_evidence"
        return check_expected(row)
    row["attempted"] = True
    outcome, wall, code = capture(args, folder, "proof", proof_args(args, subcommand, values), args.timeout_seconds)
    update_from_rift(row, outcome)
    if row["token_usage"] is None:
        row["token_usage"] = standalone_token_usage(folder / "proof/transcript.jsonl")
        if row["token_usage"] is not None:
            row["token_usage_source"] = "single_task_codex_thread_total"
    row["benchmark_wall_ms"] = wall
    row["cli_exit_code"] = code
    return check_expected(row)


def elapsed_between(first, last):
    if first is None or last is None:
        return None
    return last["elapsed_ms"] - first["elapsed_ms"]


def strict_rows(args, session, solve, evidence_kind, timing_perturbed):
    events = read_events(session / "events.jsonl")
    claims = {
        item["id"]: item for item in events
        if item["type"] == "claim_received" and item.get("lane") == "adaptive"
        and item.get("claim", {}).get("type") == "dual_bound"
    }
    row_captures = {}
    tasks = {}
    for event in events:
        for effect in event.get("effects", []):
            kind = effect["type"]
            if kind == "create_proof_task":
                binding = effect.get("binding", {})
                tasks[binding.get("claim_id")] = binding.get("task_id")
            if kind == "claim_changed" and effect["claim_id"] in claims:
                row_captures[effect["claim_id"]] = effect["disposition"]
    ended = {event["result"]["binding"]["claim_id"] if "binding" in event["result"] else event["result"]["claim_id"]: event
             for event in events if event["type"] == "proof_finished"}
    start_events = [event for event in events if event["type"] == "proof_agent_started"]
    started = {event["claim_id"]: event for event in start_events}
    candidate = {event["claim_id"]: event for event in events if event["type"] == "proof_candidate_archived"}
    baseline = solve.get("baseline") or {}
    solver = (baseline.get("backend") or args.solver) if args.worker == "native" else args.solver
    rows = []
    for claim_id, item in (claims.items() if claims else [(None, None)]):
        attributed = item["claim"] if item else {}
        row = row_for(args, {
            "instance_id": args.instance_id,
            "claim_id": claim_id,
            "claim_kind": attributed.get("type"),
            "bound": attributed.get("value"),
            "mathematical_proof_category": args.category,
            "model_hash": solve.get("model_id"),
            "objective_sense": solve.get("objective_sense"),
            "source_session_id": solve.get("session_id"),
        }, "C", evidence_kind)
        row["provenance"].update({"adaptive_agent": args.adaptive_agent, "proof_agent": args.proof_agent,
                                 "worker": args.worker, "solver": solver, "timing_perturbed": timing_perturbed})
        row["artifacts"]["session"] = str(session)
        row["controller_disposition"] = row_captures.get(claim_id)
        row["solve_status"] = solve.get("status")
        termination = solve.get("termination") or {}
        row["termination_reason"] = termination.get("reason")
        row["termination_trust"] = termination.get("trust")
        row["termination_supporting_claims"] = termination.get("supporting_claims")
        row["claim_evidence_hash"] = attributed.get("evidence")
        row["scheduled"] = claim_id in tasks
        row["proof_agent_started"] = claim_id in started
        row["attempted"] = row["proof_agent_started"] or claim_id in ended
        row["execution_task_id"] = tasks.get(claim_id)
        complete = ended.get(claim_id)
        if complete:
            update_from_rift(row, complete["result"])
            if not timing_perturbed:
                if row["proof_generation_ms"] is None:
                    row["proof_generation_ms"] = elapsed_between(started.get(claim_id), candidate.get(claim_id))
            else:
                # Keep deliberately perturbed integration runs out of comparative timing.
                row["total_task_ms"] = None
                row["proof_generation_ms"] = None
                row["lean_verification_ms"] = None
        else:
            row["failure_reason"] = ("Proof task did not emit a terminal result" if row["scheduled"] else
                                     "No proof task was recorded for the Adaptive finite bound" if claim_id is not None else
                                     "Solve completed without an Adaptive finite bound")
            row["failure_category"] = "integration_no_verdict" if row["scheduled"] else "integration_no_task"
            if row["attempted"]:
                row["verdict"] = "error"
        if row["verdict"] == "cancelled" and row["termination_reason"] == "time_limit":
            row["failure_category"] = "integration_solve_time_limit"
        if row["token_usage"] is None and row["proof_agent_started"] and len(start_events) == 1:
            usage, complete = single_strict_turn_usage(session / "proof/transcript.jsonl")
            if usage is not None:
                row["token_usage"] = usage
                row["token_usage_source"] = "single_strict_proof_turn_latest_update"
                row["token_usage_complete"] = complete
        rows.append(check_expected(row))
    return rows


def rift_data_dir():
    if os.environ.get("RIFT_DATA_DIR"):
        return Path(os.environ["RIFT_DATA_DIR"])
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/rift"
    base = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local/share"))
    return base / "rift"


def run_strict(args):
    folder = make_artifact_dir(args, args.instance_id, "solve")
    values = ["solve", args.model.resolve(), "--proof-mode", "strict", "--time-limit",
              args.time_limit, "--proof-task-seconds", args.proof_task_seconds, "--no-tui",
              "--no-observer", "--format", "json", "--output", folder / "solve.json"]
    if args.project:
        values.extend(["--proof-project", args.project])
    if args.backend:
        values.extend(["--backend", args.backend])
    if args.threads:
        values.extend(["--threads", args.threads])
    result, wall, code = capture(args, folder, "solve", values, args.time_limit + 60)
    solve_json = folder / "solve.json"
    if not result.get("session_id") and solve_json.is_file():
        result = read_json(solve_json)
    if result.get("session_id"):
        session = (args.data_dir or rift_data_dir()) / "runs" / result["session_id"]
        if (session / "events.jsonl").is_file():
            rows = strict_rows(args, session.resolve(), result, "live_controller", args.timing_perturbed)
            for row in rows:
                row["artifacts"]["benchmark_directory"] = str(folder)
                row["cli_exit_code"] = code
                row["benchmark_wall_ms"] = None if args.timing_perturbed else wall
            return rows
    row = row_for(args, {"instance_id": args.instance_id, "mathematical_proof_category": args.category},
                  "C", "live_controller")
    row["failure_reason"] = result.get("detail") or "Strict session event archive is missing"
    row["failure_category"] = "integration_setup"
    row["artifacts"]["benchmark_directory"] = str(folder)
    row["benchmark_wall_ms"] = None if args.timing_perturbed else wall
    row["cli_exit_code"] = code
    return [check_expected(row)]


def fixture_cases(manifest):
    for instance in read_json(manifest)["instances"]:
        for claim in instance["claims"]:
            case = {**instance, **claim}
            for name in ("model", "candidate", "evidence"):
                case[name] = resolve(manifest.parent, case.get(name))
            yield case


def history_cases(manifest):
    contents = read_json(manifest)
    for entry in contents.get("cases", contents.get("instances", [])):
        case = dict(entry)
        for name in ("session", "model", "adaptive_workspace", "adaptive_transcript", "evidence"):
            case[name] = resolve(manifest.parent, case.get(name))
        yield case


def selected(args, cases):
    cases = list(cases)
    if not args.case:
        return cases
    selected_cases = []
    for selector in args.case:
        instance, sep, claim = selector.partition(":")
        matching = [case for case in cases if case["instance_id"] == instance
                    and (not sep or str(case.get("claim_id")) == claim)]
        if not matching:
            raise ValueError(f"Unknown benchmark selector {selector!r}")
        for case in matching:
            if case not in selected_cases:
                selected_cases.append(case)
    return selected_cases


def append_result(file, row):
    file.write(json.dumps(row, ensure_ascii=False, allow_nan=False) + "\n")
    file.flush()
    status = row["verdict"]
    print(f"{row['suite']} {row['instance_id']}:{row['claim_id']} {status}", flush=True)


def append_batch(args, file, cases, function):
    unexpected = False
    with ThreadPoolExecutor(max_workers=args.jobs) as threads:
        futures = [threads.submit(function, args, case) for case in cases]
        for future in as_completed(futures):
            row = future.result()
            append_result(file, row)
            unexpected |= row["matches_expected"] is False
    return unexpected


def add_batch_options(parser, history=False):
    parser.add_argument("--manifest", type=Path, required=history, default=None if history else HERE / "cases.json")
    parser.add_argument("--case", action="append", default=[], help="instance or instance:claim selector (repeatable)")
    parser.add_argument("--jobs", type=int, choices=range(1, 5), default=1)


def add_strict_options(parser):
    parser.add_argument("--instance-id", required=True)
    parser.add_argument("--category", default="unclassified")
    parser.add_argument("--adaptive-agent", choices=["codex", "mock"], default="codex")
    parser.add_argument("--proof-agent", choices=["codex", "mock"], default="codex")
    parser.add_argument("--worker", choices=["native", "mock"], default="native")
    parser.add_argument("--solver", default="highs")
    parser.add_argument("--timing-perturbed", action="store_true", help="exclude intentionally altered timing from statistics")


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rift", default=os.environ.get("RIFT_BIN", "rift"))
    parser.add_argument("--project", type=Path, help="built proof-lean project; otherwise RIFT resolves it")
    parser.add_argument("--results", required=True, type=Path, help="unified JSONL file")
    parser.add_argument("--artifacts", type=Path, default=Path(tempfile.gettempdir()) / "rift-proof-phase2")
    parser.add_argument("--experiment-id", default=uuid.uuid4().hex)
    parser.add_argument("--task-seconds", type=int, help="internal task duration for proof commands")
    parser.add_argument("--timeout-seconds", type=int, default=420, help="outer proof-command wall timeout")
    commands = parser.add_subparsers(dest="command", required=True)
    add_batch_options(commands.add_parser("deterministic", help="verify prepared fixture terms without LLM calls"))
    add_batch_options(commands.add_parser("synthetic", help="use real Codex with declared synthetic fixture evidence"))
    add_batch_options(commands.add_parser("historical", help="replay archived claims with real Codex"), history=True)
    strict = commands.add_parser("strict", help="run native Strict or an explicitly labeled test integration")
    strict.add_argument("model", type=Path)
    strict.add_argument("--data-dir", type=Path, help="RIFT data directory containing the session archive")
    strict.add_argument("--time-limit", type=int, default=300)
    strict.add_argument("--proof-task-seconds", type=int, default=180)
    strict.add_argument("--threads", type=int)
    strict.add_argument("--backend", choices=["highs", "scip", "copt", "gurobi"])
    add_strict_options(strict)
    harvest = commands.add_parser("harvest-strict", help="record an existing Strict solve archive")
    harvest.add_argument("session", type=Path)
    add_strict_options(harvest)
    summary = commands.add_parser("summary", help="summarize an existing results JSONL file")
    summary.add_argument("--output", type=Path)
    return parser.parse_args()


def main():
    args = arguments()
    if args.command == "summary":
        write_summary(read_events(args.results), args.output)
        return 0
    args.artifacts.mkdir(parents=True, exist_ok=True, mode=0o700)
    args.results.parent.mkdir(parents=True, exist_ok=True)
    if args.project:
        args.project = args.project.resolve()
    if args.timeout_seconds < 1:
        raise ValueError("--timeout-seconds must be positive")
    with args.results.open("a", encoding="utf-8") as file:
        if args.command == "deterministic":
            cases = selected(args, fixture_cases(args.manifest))
            return int(append_batch(args, file, cases, deterministic))
        if args.command == "synthetic":
            cases = selected(args, fixture_cases(args.manifest))
            cases = [case for case in cases if case.get("expected_verdict") in {"verified", "disproved"}]
            append_batch(args, file, cases, real_proof)
        elif args.command == "historical":
            cases = selected(args, history_cases(args.manifest))
            append_batch(args, file, cases, lambda options, case: real_proof(options, case, historical=True))
        elif args.command == "strict":
            for row in run_strict(args):
                append_result(file, row)
        elif args.command == "harvest-strict":
            session = args.session.resolve()
            for row in strict_rows(args, session, read_json(session / "result.json"),
                                   "live_controller", args.timing_perturbed):
                append_result(file, row)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, KeyError) as exc:
        sys.exit(f"benchmark: {exc}")
