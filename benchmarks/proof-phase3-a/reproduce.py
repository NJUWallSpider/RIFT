#!/usr/bin/env python3
"""Run Workstream A comparisons with durable inputs, results and transcripts."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from uuid import UUID

HERE = Path(__file__).resolve().parent
PHASE2 = HERE.parent / "proof-phase2"
ROOT = HERE.parents[1]
PHASE2_PROMPT_SHA256 = "e257ad39f97655b835ce02415cadc21afc2700d0ee097afb14bf3b2a1fbc4892"
sys.path.insert(0, str(PHASE2))
import run as phase2


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def key(case):
    return case["instance_id"], case["claim_id"]


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True, help="new directory on persistent storage")
    parser.add_argument("--rift", default=os.environ.get("RIFT_BIN", "rift"))
    parser.add_argument("--project", type=Path, help="built Lean project")
    commands = parser.add_subparsers(dest="command", required=True)
    offline = commands.add_parser("offline", help="check constructed regression candidates")
    offline.add_argument("--manifest", type=Path, default=HERE / "fixtures/cases.json")
    offline.add_argument("--case", action="append", default=[])
    recovered = commands.add_parser("recovered", help="check only byte-matched Phase 2 original candidates")
    for command in (offline, recovered):
        command.add_argument("--variant", choices=("before", "after"), required=True)
        command.add_argument("--task-seconds", type=int, default=100)
        command.add_argument("--timeout-seconds", type=int, default=130)
        command.add_argument("--jobs", type=int, choices=range(1, 5), default=1)
    real = commands.add_parser("agent", help="new Agent sessions on the same six Phase 2 inputs")
    real.add_argument("--model", help="pin the Codex model if the original choice is known")
    real.add_argument("--effort", default="high", help="Codex reasoning effort (default: high)")
    real.add_argument("--jobs", type=int, choices=(1, 2), default=2)
    real.set_defaults(task_seconds=160, timeout_seconds=200, variant="after")
    paired = commands.add_parser("paired", help="verify the new Agent's archived candidates with the old verifier")
    paired.add_argument("--agent-run", required=True, type=Path)
    paired.add_argument("--jobs", type=int, choices=(1, 2), default=1)
    paired.set_defaults(task_seconds=100, timeout_seconds=130, variant="before")
    return parser.parse_args()


def run_metadata(args):
    binary = shutil.which(args.rift)
    if not binary:
        raise ValueError(f"RIFT executable could not be located: {args.rift}")
    args.rift = str(Path(binary).resolve())
    if args.project:
        args.project = args.project.resolve(strict=True)
    version = subprocess.run([args.rift, "--version"], capture_output=True, text=True, check=True)
    return {
        "recorded_at": datetime.now(timezone.utc).isoformat(),
        "command": sys.argv,
        "run_kind": args.command,
        "variant": args.variant,
        "rift_binary": args.rift,
        "rift_binary_sha256": sha256(Path(args.rift)),
        "rift_version": version.stdout.strip(),
        "lean_project": str(args.project) if args.project else os.environ.get("RIFT_PROOF_PROJECT"),
        "task_seconds": args.task_seconds,
        "outer_timeout_seconds": args.timeout_seconds,
        "jobs": args.jobs,
    }


def archive_inputs(args, cases):
    inputs = args.output / "inputs"
    for name in ("models", "evidence", "candidates"):
        (inputs / name).mkdir(parents=True)
    index = []
    archived_models = {}
    for case in cases:
        original_model = case["model"]
        if original_model not in archived_models:
            suffix = "".join(original_model.suffixes)
            copy = inputs / "models" / (case["instance_id"] + suffix)
            shutil.copyfile(original_model, copy)
            archived_models[original_model] = copy
        case["model"] = archived_models[original_model]
        name = f"{case['instance_id']}-{case['claim_id']}"
        for field, directory in (("evidence", "evidence"), ("candidate", "candidates")):
            source = case.get(field)
            if source is not None:
                copy = inputs / directory / (name + source.suffix)
                shutil.copyfile(source, copy)
                case[field] = copy
        description = {"instance_id": case["instance_id"], "claim_id": case["claim_id"], "bound": case["bound"]}
        for field in ("model", "evidence", "candidate"):
            if case.get(field):
                artifact = case[field]
                description[field] = {"path": str(artifact.relative_to(args.output)), "sha256": sha256(artifact)}
        index.append(description)
    write_json(inputs / "index.json", index)


def original_cases():
    original = {
        key(r): r["phase2_result"]
        for r in phase2.read_events(HERE / "original-candidates.jsonl")
    }
    selected = []
    for case in phase2.fixture_cases(PHASE2 / "cases.json"):
        baseline = original.get(key(case))
        if baseline:
            case["phase2_baseline"] = baseline
            selected.append(case)
    if len(selected) != 6 or {key(case) for case in selected} != set(original):
        raise ValueError("Expected exactly the six frozen Phase 2 comparison tasks")
    return selected


def prepare_frozen(args, cases):
    for case in cases:
        folder = args.output / "prepared" / f"{case['instance_id']}-{case['claim_id']}"
        folder.mkdir(parents=True)
        result, _, _ = phase2.capture(args, folder, "prepare", phase2.proof_args(args, "prepare", [
            case["model"], "--bound", case["bound"], "--output", folder / "task",
        ]), args.timeout_seconds)
        original = case["phase2_baseline"]
        if result.get("status") != phase2.PREPARE_SUCCESS:
            raise ValueError(f"Cannot prepare {key(case)}: {result.get('detail', result)}")
        if any(result.get(field) != original[field] for field in ("model_hash", "target_hash")):
            raise ValueError(f"Frozen model or target does not match Phase 2 for {key(case)}")
        case["prepared_task"] = Path(result["task_path"])


def verify_trial(args, case, row):
    row["attempted"] = True
    folder = phase2.make_artifact_dir(args, *key(case))
    row["artifacts"] = {"directory": str(folder), "prepared_task": str(case["prepared_task"])}
    result, wall, code = phase2.capture(args, folder, "verify", phase2.proof_args(args, "verify", [
        case["prepared_task"], case["candidate"],
    ]), args.timeout_seconds)
    phase2.update_from_rift(row, result)
    row["cli_exit_code"] = code
    row["benchmark_wall_ms"] = wall
    row["total_task_ms"] = wall
    return row


def recovered_trial(args, case):
    row = phase2.row_for(args, case, "A", "phase2_candidate_b3_recovered")
    row = verify_trial(args, case, row)
    row["verifier_variant"] = args.variant
    row["original_hash_match"] = row["proof_hash"] == case["phase2_baseline"]["proof_hash"]
    row = phase2.check_expected(row)
    if not row["original_hash_match"]:
        row["matches_expected"] = False
    return row


def pair_candidates(agent_run, cases, results):
    by_case = {key(row): row for row in results}
    if len(by_case) != len(results) or not by_case.keys() <= {key(case) for case in cases}:
        raise ValueError("Agent archive contains duplicate or unexpected cases")
    artifacts = (agent_run / "artifacts").resolve()
    if not artifacts.is_relative_to(agent_run):
        raise ValueError("Agent artifacts directory is outside the run archive")
    for case in cases:
        row = by_case.get(key(case))
        case["agent_result"] = row
        case["candidate"] = None
        if row is None or not row.get("proof_hash"):
            continue
        original = case["phase2_baseline"]
        if any(row.get(field) != original[field] for field in ("model_hash", "target_hash")):
            case["pairing_error"] = "New Agent model or target hash differs from Phase 2"
            continue
        task_id = row.get("execution_task_id")
        directory = row.get("artifacts", {}).get("directory")
        if not isinstance(task_id, str) or not isinstance(directory, str):
            case["pairing_error"] = "New Agent result does not identify the archived proof task"
            continue
        try:
            task = str(UUID(task_id))
        except ValueError:
            case["pairing_error"] = "New Agent result does not identify a valid proof task"
            continue
        name = Path(directory).name
        candidate = (artifacts / name / "proof" / "tasks" / task / "Candidate.lean").resolve()
        if not candidate.is_relative_to(artifacts) or not candidate.is_file():
            case["pairing_error"] = "Archived candidate file is missing or outside the Agent archive"
            continue
        case["candidate"] = candidate


def paired_trial(args, case):
    row = phase2.row_for(args, case, "A", "phase3_agent_candidate_paired")
    baseline = case["phase2_baseline"]
    agent = case.get("agent_result") or {}
    row.update({
        "verifier_variant": args.variant,
        "phase2_verdict": baseline["verdict"],
        "phase2_candidate_hash": baseline["proof_hash"],
        "phase2_model_hash": baseline["model_hash"],
        "phase2_target_hash": baseline["target_hash"],
        "phase3_agent_experiment_id": agent.get("experiment_id"),
        "phase3_agent_task_id": agent.get("execution_task_id"),
        "phase3_agent_verdict": agent.get("verdict"),
        "phase3_agent_candidate_hash": agent.get("proof_hash"),
        "paired_hashes_match": None,
    })
    if case.get("pairing_error"):
        row.update(verdict="error", failure_category="paired_artifact_mismatch",
                   failure_reason=case["pairing_error"], matches_expected=False)
        return row
    if not case["candidate"]:
        if not agent:
            row.update(failure_category="paired_agent_result_missing", failure_reason="No new Agent result")
        else:
            row.update(failure_category="paired_no_candidate",
                       failure_reason="No candidate with a recorded RIFT proof hash")
        return row
    row = verify_trial(args, case, row)
    row["paired_hashes_match"] = all(
        row[field] == agent[field] for field in ("model_hash", "target_hash", "proof_hash")
    )
    if not row["paired_hashes_match"]:
        row.update(unpaired_verifier_verdict=row["verdict"], verdict="error",
                   failure_category="paired_artifact_mismatch",
                   failure_reason="Old verifier did not confirm the new Agent's model, target and candidate hashes")
    row = phase2.check_expected(row)
    # The old verifier's mathematical verdict is an observation, independent of archive integrity.
    row["matches_expected"] = None if row["paired_hashes_match"] else False
    return row


def configuration(args, metadata):
    path = args.output / "proof-config.toml"
    # Standalone proof uses these values even when config show omits the Off-mode table.
    lines = ["[proof]", f"effort = {json.dumps(args.effort)}", "cpus = 1"]
    if args.model:
        lines.append(f"model = {json.dumps(args.model)}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    os.environ["RIFT_CONFIG_FILE"] = str(path)
    metadata["proof_model_requested"] = args.model
    metadata["proof_effort"] = args.effort
    metadata["proof_cpus"] = 1
    original_prompt = ROOT / "prompts/proof.md"
    saved_prompt = args.output / "inputs/proof-prompt.md"
    shutil.copyfile(original_prompt, saved_prompt)
    metadata["proof_prompt_snapshot_sha256"] = sha256(saved_prompt)
    metadata["phase2_proof_prompt_sha256"] = PHASE2_PROMPT_SHA256
    if metadata["proof_prompt_snapshot_sha256"] != PHASE2_PROMPT_SHA256:
        raise ValueError("Proof prompt no longer matches the Phase 2 baseline")
    metadata["original_agent_model_confirmed"] = False


def agent_trial(args, case):
    row = phase2.real_proof(args, case)
    baseline = case["phase2_baseline"]
    row["phase2_verdict"] = baseline["verdict"]
    row["phase2_candidate_hash"] = baseline["proof_hash"]
    identity = ("model_hash", "target_hash")
    row["model_and_target_consistent_with_phase2"] = (
        all(row[field] == baseline[field] for field in identity)
        if all(row[field] is not None for field in identity) else None
    )
    directory = Path(row["artifacts"]["directory"])
    prompt = directory / "proof/prompt.md"
    row["actual_prompt_sha256"] = sha256(prompt) if prompt.is_file() else None
    expected_prompt = args.output / "inputs/proof-prompt.md"
    row["actual_prompt_matches_snapshot"] = (
        row["actual_prompt_sha256"] == sha256(expected_prompt) if prompt.is_file() else None
    )
    evidence = directory / "adaptive-workspace/evidence.txt"
    row["evidence_matches_phase2_fixture_text"] = (
        evidence.read_text(encoding="utf-8") == case["evidence"].read_text(encoding="utf-8")
        if evidence.is_file() else None
    )
    row["proof_agent_threads"] = [
        phase2.read_json(path) for path in sorted((directory / "proof").glob("agent-model-*.json"))
    ]
    if any(row[field] is False for field in (
        "model_and_target_consistent_with_phase2",
        "actual_prompt_matches_snapshot",
        "evidence_matches_phase2_fixture_text",
    )):
        row["matches_expected"] = False
    return row


def main():
    args = arguments()
    if not 0 < args.task_seconds < args.timeout_seconds:
        raise ValueError("Budgets require 0 < task seconds < outer timeout seconds")
    args.output = args.output.resolve()
    transient = {Path(tempfile.gettempdir()).resolve(), Path("/tmp"), Path("/var/tmp"), Path("/dev/shm")}
    if any(args.output == path or path in args.output.parents for path in transient):
        raise ValueError("Choose an artifact directory outside the operating system's temporary directories")
    args.experiment_id = f"phase3-a-{args.command}-{args.variant}-{args.output.name}"
    metadata = run_metadata(args)
    args.output.mkdir(parents=True, mode=0o700)
    args.artifacts = args.output / "artifacts"
    args.artifacts.mkdir(mode=0o700)
    args.results = args.output / "results.jsonl"

    if args.command == "offline":
        cases = phase2.selected(args, phase2.fixture_cases(args.manifest))
        metadata["fixture_manifest_sha256"] = sha256(args.manifest)
        if args.variant == "before":
            for case in cases:
                case["expected_verdict"] = case.get("expected_before", "unknown")
        archive_inputs(args, cases)
        write_json(args.output / "run.json", metadata)
        with args.results.open("x", encoding="utf-8") as file:
            return int(phase2.append_batch(args, file, cases, phase2.deterministic))

    cases = original_cases()
    if args.command == "recovered":
        selected = []
        for case in cases:
            path = HERE / "recovered" / f"{case['instance_id']}-{case['claim_id']}.lean"
            if path.is_file():
                case["candidate"] = path
                if args.variant == "before":
                    case["expected_verdict"] = case["phase2_baseline"]["verdict"]
                selected.append(case)
        if not selected:
            raise ValueError("No recovered originals to check")
        archive_inputs(args, selected)
        write_json(args.output / "run.json", metadata)
        prepare_frozen(args, selected)
        with args.results.open("x", encoding="utf-8") as file:
            return int(phase2.append_batch(args, file, selected, recovered_trial))

    if args.command == "paired":
        agent_run = args.agent_run.resolve(strict=True)
        agent_metadata = phase2.read_json(agent_run / "run.json")
        if agent_metadata.get("run_kind") != "agent" or agent_metadata.get("variant") != "after":
            raise ValueError("Expected a new Agent run using the revised verifier")
        metadata["agent_run"] = str(agent_run)
        results = args.output / "agent-results.jsonl"
        shutil.copyfile(agent_run / "results.jsonl", results)
        pair_candidates(agent_run, cases, phase2.read_events(results))
        archive_inputs(args, cases)
        write_json(args.output / "run.json", metadata)
        prepare_frozen(args, [case for case in cases if case["candidate"]])
        with args.results.open("x", encoding="utf-8") as file:
            return int(phase2.append_batch(args, file, cases, paired_trial))

    for case in cases:
        case["candidate"] = None
    archive_inputs(args, cases)
    configuration(args, metadata)
    write_json(args.output / "run.json", metadata)
    prepare_frozen(args, cases)
    with args.results.open("x", encoding="utf-8") as file:
        phase2.append_batch(args, file, cases, agent_trial)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
