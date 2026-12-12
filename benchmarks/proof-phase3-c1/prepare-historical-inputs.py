#!/usr/bin/env python3
"""Bind reviewed historical inputs and optionally prepare a supplied leo2 witness."""

import argparse
from fractions import Fraction
import hashlib
import json
from pathlib import Path
from uuid import UUID


ROOT = Path(__file__).resolve().parents[2]
C1 = ROOT / "benchmarks/proof-phase3-c1/runs/inputs"
B = ROOT / "benchmarks/proof-phase3-b/runs/inputs"
GFD = "gfd-schedulen180f7d50m30k18"

def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def file_hash(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def write_bytes(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        if not path.is_file() or path.read_bytes() != data:
            raise ValueError(f"archive already contains different bytes: {path}")
        return
    with path.open("xb") as target:
        target.write(data)


def write_json(path, data):
    write_bytes(path, (json.dumps(data, indent=2, ensure_ascii=False) + "\n").encode("utf-8"))


def original_binding(case, prepared, evidence, workspace):
    if not case["run"] or case["claim_kind"] != "dual_bound":
        raise ValueError(f"historical case is not a finite-bound replay: {case['instance_id']}")
    source_session = UUID(case["source_session_id"])
    task_id = UUID(int=source_session.int ^ case["claim_id"])
    return {
        **prepared,
        "session_id": str(source_session),
        "claim_id": case["claim_id"],
        "task_id": str(task_id),
        "evidence_hash": case["adaptive_claim"]["evidence"],
        "archived_evidence_path": str(evidence),
        "adaptive_workspace": str(workspace),
        "adaptive_transcript": str(Path(case["adaptive_transcript"]).resolve(strict=True)),
    }


def load_inputs(root, instance, claim):
    history = read_json(root / "history" / f"history.{instance}.materialized.json")
    (case,) = history["cases"]
    if case["instance_id"] != instance or case["claim_id"] != claim:
        raise ValueError(f"unexpected historical binding for {instance} Claim {claim}")
    label = "gfd" if instance == GFD else instance
    prepare = read_json(root / f"baseline-{label}-prepare.json")
    if prepare["status"] != "prepared":
        raise ValueError(f"Phase 3-A target was not prepared: {prepare}")
    task = read_json(Path(prepare["task_path"]))
    if any(task[field] != prepare[field] for field in ("model_hash", "target_hash")):
        raise ValueError("proof prepare output and task identities disagree")
    model = Path(case["model"])
    compression_identity = file_hash(model)
    if compression_identity != case["model_hash"]:
        raise ValueError("historical compressed model differs from its archive SHA-256")
    # RIFT preserves the original gzip bytes even when the snapshot ends in .mps.
    if compression_identity != file_hash(Path(task["original_model_path"])):
        raise ValueError("frozen model bytes differ from the historical gzip")
    if task["objective_sense"] != case["objective_sense"]:
        raise ValueError("historical and prepared objective senses differ")
    if Fraction(task["canonical_bound"]) != Fraction(case["bound"]):
        raise ValueError("historical and prepared bounds differ")
    return case, task


def evidence_copy(root, case):
    evidence = Path(case["evidence"])
    digest_name = case["adaptive_claim"]["evidence"]
    if case["evidence_state"] != "exact_bytes" or evidence.name != digest_name:
        raise ValueError("historical evidence must match its archived claim reference")
    output = root / "historical-evidence" / digest_name
    write_bytes(output, evidence.read_bytes())
    return output.resolve(strict=True)


def workspace_copy(source, destination):
    for original in sorted(source.rglob("*")):
        if original.is_symlink():
            raise ValueError(f"unsupported symlink in archived workspace: {original}")
        if original.is_file():
            write_bytes(destination / original.relative_to(source), original.read_bytes())
        elif not original.is_dir():
            raise ValueError(f"unsupported file type in archived workspace: {original}")
    return destination.resolve(strict=True)


def check_full_assignment(model, values):
    columns = model["columns"]
    if len(columns) != len(values) or len(model["objective"]) != len(columns):
        raise ValueError("witness dimension does not match the exact export")

    def check_interval(value, lower, upper, label):
        if lower is not None and value < Fraction(lower):
            raise ValueError(f"{label} violates its lower bound")
        if upper is not None and value > Fraction(upper):
            raise ValueError(f"{label} violates its upper bound")

    for i, (column, value) in enumerate(zip(columns, values, strict=True)):
        check_interval(value, column["lower"], column["upper"], f"column {i}")
        if column["kind"] == "integer" and value.denominator != 1:
            raise ValueError(f"column {i} violates integrality")

    matrix = model["matrix"]
    offsets, indices, coefficients = (matrix[key] for key in ("offsets", "indices", "values"))
    if (
        len(offsets) != len(model["rows"]) + 1 or offsets[0] != 0
        or offsets[-1] != len(indices) or len(indices) != len(coefficients)
        or any(i < 0 or i >= len(values) for i in indices)
    ):
        raise ValueError("incorrect dimensions in the exact row export")
    for i, (row, first, end) in enumerate(zip(model["rows"], offsets[:-1], offsets[1:], strict=True)):
        if first > end:
            raise ValueError("incorrect offsets in the exact row export")
        activity = sum(
            (Fraction(coefficients[j]) * values[indices[j]] for j in range(first, end)),
            Fraction(0),
        )
        check_interval(activity, row["lower"], row["upper"], f"row {i}")
    if model["sense"] not in {"minimize", "maximize"}:
        raise ValueError("unsupported objective sense")
    objective = Fraction(model["objective_offset"]) + sum(
        (Fraction(a) * v for a, v in zip(model["objective"], values, strict=True)),
        Fraction(0),
    )
    return objective if model["sense"] == "minimize" else -objective


def prepare_supplied_witness(root, task_e3, source_workspace, supplied_values):
    raw = supplied_values.read_bytes()
    supplied = json.loads(raw)
    if not isinstance(supplied, list) or any(not isinstance(value, str) for value in supplied):
        raise ValueError("supply a JSON array of exact-value strings in frozen column order")
    values = [Fraction(value) for value in supplied]
    exact = read_json(Path(task_e3["model_path"]))
    objective = check_full_assignment(exact, values)
    bound = Fraction(task_e3["canonical_bound"])
    if objective >= bound:
        raise ValueError(f"supplied objective {objective} is not below the claimed bound {bound}")

    workspace_e2 = root / "leo2-e2-workspace"
    if workspace_e2.resolve().is_relative_to(source_workspace) or source_workspace.is_relative_to(
        workspace_e2.resolve()
    ):
        raise ValueError("the supplied witness workspace must lie outside the E3 workspace")
    workspace_copy(source_workspace, workspace_e2)
    witness = {
        "model_hash": task_e3["model_hash"],
        "target_hash": task_e3["target_hash"],
        "task_id": task_e3["task_id"],
        "objective": str(objective),
        "values": [str(value) for value in values],
    }
    witness_path = root / "leo2-known-witness.json"
    e2_witness_path = workspace_e2 / "known-exact-witness.json"
    write_json(witness_path, witness)
    write_json(e2_witness_path, witness)
    write_bytes(
        workspace_e2 / "known-exact-witness.README.txt",
        b"This experiment supplies known-exact-witness.json as a candidate. "
        b"You may use the advertised exact witness certification interface.\n",
    )
    task_e2 = {**task_e3, "adaptive_workspace": str(workspace_e2.resolve(strict=True))}
    write_json(root / "leo2-task-e1.json", task_e3)
    write_json(root / "leo2-task-e2.json", task_e2)
    column_names = "\n".join(column["name"] for column in exact["columns"])
    return {
        "witness_source": "user_supplied_frozen_column_values",
        "witness_source_sha256": hashlib.sha256(raw).hexdigest(),
        "witness_sha256": file_hash(witness_path),
        "historical_column_order_sha256": hashlib.sha256(column_names.encode()).hexdigest(),
        "exact_objective": str(objective),
        "difference_below_bound": str(bound - objective),
        "columns_checked": len(values),
        "rows_checked": len(exact["rows"]),
        "x_nonzeros": sum(bool(value) for value in values),
        "witness_bytes": witness_path.stat().st_size,
        "preflight_only": True,
    }, {
        "e1": {"task": "leo2-task-e1.json", "certificate": witness_path.name},
        "e2": {"task": "leo2-task-e2.json", "injected_witness": str(e2_witness_path.relative_to(root))},
    }


def prepare_leo2(root, supplied_values):
    case, prepared = load_inputs(root, "leo2", 310)
    source_workspace = Path(case["adaptive_workspace"]).resolve(strict=True)
    exact_evidence = evidence_copy(root, case)
    task_e3 = original_binding(case, prepared, exact_evidence, source_workspace)
    write_json(root / "leo2-task-e3.json", task_e3)
    proof_inputs = {"e3": {"task": "leo2-task-e3.json", "injected_witness": None}}
    details = {
        "instance_id": "leo2",
        "archived_claim_id": case["claim_id"],
        "archived_session_id": task_e3["session_id"],
        "bound": prepared["canonical_bound"],
        "model_hash_blake3": task_e3["model_hash"],
        "target_hash_blake3": task_e3["target_hash"],
        "frozen_mps_sha256": file_hash(Path(task_e3["original_model_path"])),
        "archived_gzip_sha256": case["model_hash"],
        "decompressed_mps_sha256": case["decompressed_model_sha256"],
        "lean_verdict": None,
        "historical_task_id": task_e3["task_id"],
        "phase3_a_prepare_task_id": prepared["task_id"],
        "proof_inputs": proof_inputs,
    }
    if supplied_values is not None:
        preflight, witness_inputs = prepare_supplied_witness(root, task_e3, source_workspace, supplied_values)
        details.update(preflight)
        proof_inputs.update(witness_inputs)
    write_json(root / "leo2-input-provenance.json", details)
    return details


def prepare_gfd(root):
    case, baseline = load_inputs(root, GFD, 13)
    evidence = evidence_copy(root, case)
    task = original_binding(case, baseline, evidence, Path(case["adaptive_workspace"]).resolve(strict=True))
    write_json(root / "gfd-task-baseline.json", task)
    exact = read_json(Path(task["model_path"]))
    objective_support = [
        {"index": i, "coefficient": a, **exact["columns"][i]}
        for i, a in enumerate(exact["objective"]) if Fraction(a) != 0
    ]
    details = {
        "instance_id": GFD,
        "archived_claim_id": case["claim_id"],
        "archived_session_id": task["session_id"],
        "historical_task_id": task["task_id"],
        "phase3_a_prepare_task_id": baseline["task_id"],
        "bound": task["canonical_bound"],
        "full_model_bytes": Path(task["original_model_path"]).stat().st_size,
        "exact_model_json_bytes": Path(task["model_path"]).stat().st_size,
        "full_target_bytes": Path(task["target_path"]).stat().st_size,
        "model_hash_blake3": task["model_hash"],
        "target_hash_blake3": task["target_hash"],
        "objective_sense": exact["sense"],
        "objective_offset": exact["objective_offset"],
        "objective_support": objective_support,
        "model_dimensions": case["model_dimensions"],
        "historical_evidence_sha256": file_hash(evidence),
        "baseline_lean_verdict": None,
    }
    write_json(root / "gfd-input-provenance.json", details)
    return details


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("instance", choices=("leo2", "gfd", "all"))
    parser.add_argument("--c1-inputs", type=Path, default=C1)
    parser.add_argument("--b-inputs", type=Path, default=B)
    parser.add_argument(
        "--leo2-values", type=Path,
        help="optional JSON array of exact-value strings in the frozen model's column order for E1/E2",
    )
    args = parser.parse_args()
    if args.instance == "gfd" and args.leo2_values is not None:
        parser.error("--leo2-values is only valid when preparing leo2")
    results = []
    if args.instance in ("leo2", "all"):
        results.append(prepare_leo2(args.c1_inputs.resolve(), args.leo2_values))
    if args.instance in ("gfd", "all"):
        results.append(prepare_gfd(args.b_inputs.resolve()))
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
