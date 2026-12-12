#!/usr/bin/env python3
"""Stage designated RIFT paper-session inputs without replaying archived code."""

import argparse
from collections import Counter, defaultdict
import csv
import gzip
import hashlib
import io
import json
from pathlib import Path, PureWindowsPath
import random
import shutil
import subprocess
import tarfile
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PREFIX = "RIFT-reproducibility/"
RENDERER = "scripts/mps_transform.py"
RENDERER_SHA256 = "abb000fd228f567dcc5c42cd46a06f912e9818c0cee1e890ad9027fd5264486d"


def checksum(path, open_file=open):
    with open_file(path, "rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def member(archive, name):
    info = archive.getmember(PREFIX + name)
    if not info.isfile():
        raise ValueError(f"Archive member is not a regular file: {name}")
    return archive.extractfile(info)


def archive_csv(archive, name):
    with io.TextIOWrapper(member(archive, name), encoding="utf-8") as stream:
        return list(csv.DictReader(stream))


def archive_rows(archive, name, instance_ids):
    rows = defaultdict(list)
    with member(archive, name) as entry, gzip.GzipFile(fileobj=entry) as stream:
        for raw in stream:
            item = json.loads(raw)
            if item.get("instance_id") in instance_ids:
                rows[item["instance_id"]].append((raw, item))
    return rows


def output_path(root, relative):
    parts = relative.split("/")
    if any(not part or part in {".", ".."} or part.endswith((".", " "))
           or PureWindowsPath(part).is_reserved()
           or any(char in part for char in '\\:*?"<>|')
           or any(ord(char) < 32 for char in part) for part in parts):
        raise ValueError(f"Unsafe archived path: {relative!r}")
    path = root.joinpath(*parts)
    if path.resolve() != path or not path.is_relative_to(root):
        raise ValueError(f"Archive output path traverses an existing link: {path}")
    return path


def save(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        if not path.is_file() or path.read_bytes() != data:
            raise ValueError(f"Existing material differs from archived bytes: {path}")
        return
    with path.open("xb") as stream:
        stream.write(data)


def save_record(path, record):
    if record["state"] == "withheld":
        return None
    if record["state"] not in {"exact_bytes", "redacted", "redacted_preview"}:
        raise ValueError(f"Unknown archive state: {record['state']}")
    data = record["text"].encode("utf-8")
    if record["state"] == "exact_bytes":
        if (len(data) != record["source_bytes"]
                or hashlib.sha256(data).hexdigest() != record["source_sha256"]):
            raise ValueError(f"Archived bytes failed their source hash: {record['source']}")
    save(path, data)
    return path


def restore_context(archive, path, spec, manifest, run, rows):
    identifier = manifest["instance_id"]
    for group in ("transcript", "sources", "support"):
        for _, item in rows[group][identifier]:
            if item["run_id"] != run["run_id"] or item["model_sha256"] != run["model_sha256"]:
                raise ValueError(f"Historical record belongs to a different run: {identifier}")
    transcript_entries = rows["transcript"][identifier]
    transcript_idx = next(item for _, item in transcript_entries if item["kind"] == "transcript_index")
    projected_records = [raw for raw, item in transcript_entries if item["kind"] == "transcript_event"]
    if len(projected_records) != transcript_idx["events"]:
        raise ValueError(f"Transcript projection count differs from its index: {identifier}")
    projected = b"".join(projected_records)
    transcript = output_path(path, "adaptive/transcript.jsonl")
    if projected:
        save(transcript, projected)
    workspace = output_path(path, "adaptive/workspace")
    workspace.mkdir(parents=True, exist_ok=True)
    source_states = Counter()
    for _, item in rows["sources"][identifier]:
        if item["kind"] != "generated_source":
            continue
        state = item["state"]
        source_states[state] += 1
        if state != "withheld":
            filename = item["source"] + (".redacted.txt" if state == "redacted_preview" else "")
            save_record(output_path(workspace, filename), item)
    for dest, source in spec.get("historical_files", {}).items():
        with member(archive, f"case-studies/{spec['instance_id']}/evidence/{source}") as stream:
            save(output_path(workspace, dest), stream.read())
    support = {}
    for _, item in rows["support"][identifier]:
        if item["kind"] != "supporting_artifact":
            continue
        filename = item["source"] + (".redacted.txt" if item["state"] == "redacted" else "")
        restored = save_record(output_path(path, filename), item)
        if restored:
            support[item["source"]] = (restored, item["state"])
    events = rows["events"][identifier]
    save(output_path(path, "events.jsonl"), b"".join(raw for raw, _ in events))
    adaptive_claims = [item for _, item in events
                       if item["type"] == "claim_received" and item["lane"] == "adaptive"]
    event = next(item for item in adaptive_claims if item["id"] == spec["claim_id"])
    evidence = support.get("artifacts/evidence/" + event["claim"]["evidence"])
    return {
        "adaptive_workspace": str(workspace),
        "adaptive_transcript": str(transcript) if transcript.exists() else None,
        "evidence": str(evidence[0]) if evidence else None,
        "evidence_state": evidence[1] if evidence else "missing",
        "source_state_counts": dict(source_states),
        "transcript_projection": {key: transcript_idx[key] for key in (
            "state", "source_sha256", "source_lines", "events", "changed_texts",
        )},
        "adaptive_finite_bound_count": sum(
            item["claim"]["type"] == "dual_bound" for item in adaptive_claims
        ),
        "adaptive_claim": event["claim"],
    }


def restore_model(model, manifest, directories, renderer):
    identifier = manifest["instance_id"]
    original_name = manifest["official_file"]
    official_hash = manifest["original_sha256"]
    run_hash = manifest["anonymized_sha256"]
    if model.is_file():
        if checksum(model) != run_hash:
            raise ValueError(f"Staged model does not match the designated artifact: {model}")
        return "existing_designated_model"
    for directory in directories:
        reconstructed = directory / f"{identifier}.mps.gz"
        if reconstructed.is_file() and checksum(reconstructed) == run_hash:
            shutil.copyfile(reconstructed, model)
            return "copied_designated_model"
    originals = [directory / original_name for directory in directories]
    original = next((path for path in originals
                     if path.is_file() and checksum(path) == official_hash), None)
    if original is None:
        return ("official_model_hash_mismatch"
                if any(path.exists() for path in originals) else "official_model_missing")
    if manifest["preparation_variant"] != "standard":
        return "archive_recipe_variant_unsupported"
    with tempfile.TemporaryDirectory(dir=model.parent) as temporary:
        stage = Path(temporary) / "model.mps.gz"
        parsed = renderer["inflate"](original)
        if renderer["canonical"](parsed) != manifest["canonical_sha256"]:
            raise ValueError(f"Canonical model hash differs from the archive: {identifier}")
        renderer["render"](stage, parsed, identifier, random.Random(f"42/{original_name}"))
        if checksum(stage) != run_hash:
            raise ValueError(f"Reconstructed gzip differs from its designated hash: {identifier}")
        with stage.open("rb") as source, model.open("xb") as output:
            shutil.copyfileobj(source, output)
    return "reconstructed_designated_model"


def exact_export(checker, model, destination, timeout):
    if not checker or not model.is_file():
        return "unconfirmed", None
    detail = output_path(destination, "exact-export.stderr")
    result = output_path(destination, "exact-model.json")
    try:
        command = [checker, "--exact-model", str(model)]
        with result.open("wb") as stdout, detail.open("wb") as stderr:
            process = subprocess.run(command, stdout=stdout, stderr=stderr, timeout=timeout, check=False)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return "unconfirmed", str(exc)
    diagnostic = detail.read_text(encoding="utf-8", errors="replace")[-4000:].strip()
    with result.open("rb") as stream:
        first_byte = stream.read(1)
    if process.returncode == 0 and first_byte == b"{":
        return "supported", diagnostic or None
    status = {3: "invalid", 4: "unsupported"}.get(process.returncode, "unconfirmed")
    return (status,
            diagnostic or f"Exact exporter returned {process.returncode}")


def read_renderer(archive):
    # Load only the deterministic model renderer from the pinned archive.
    with member(archive, RENDERER) as stream:
        content = stream.read()
    if hashlib.sha256(content).hexdigest() != RENDERER_SHA256:
        raise ValueError("Archived recipe does not match the pinned renderer hash")
    namespace = {}
    exec(compile(content, RENDERER, "exec"), namespace)
    return namespace


def build_inventory(archive, args, config):
    specs = [spec for spec in config["instances"] if not args.instance or spec["instance_id"] in args.instance]
    unknown = set(args.instance) - {spec["instance_id"] for spec in specs}
    if unknown:
        raise ValueError(f"Unknown designated instance: {', '.join(sorted(unknown))}")
    manifests = {row["official_file"][:-7]: row for row in archive_csv(archive, "instances/manifest.csv")}
    run_index = {row["instance_id"]: row for row in archive_csv(archive, "results/run-index.csv")
                 if row["system"] == "RIFT"}
    ids = {manifests[spec["instance_id"]]["instance_id"] for spec in specs}
    rows = {
        key: archive_rows(archive, filename, ids) for key, filename in (
            ("transcript", "data/agent-transcripts.jsonl.gz"),
            ("sources", "data/generated-sources.jsonl.gz"),
            ("support", "data/supporting-artifacts.jsonl.gz"),
            ("events", "results/rift-events.jsonl.gz"),
        )
    }
    renderer = read_renderer(archive)
    cases = []
    for spec in specs:
        name = spec["instance_id"]
        manifest = manifests[name]
        run = run_index[manifest["instance_id"]]
        if run["model_sha256"] != manifest["anonymized_sha256"]:
            raise ValueError(f"Manifest and run index disagree: {name}")
        destination = output_path(args.output, name)
        destination.mkdir(exist_ok=True)
        context = restore_context(archive, destination, spec, manifest, run, rows)
        model = output_path(destination, "model.mps.gz")
        model_state = restore_model(model, manifest, args.model_dir, renderer)
        support, support_detail = exact_export(args.exact_checker, model, destination, args.export_timeout)
        claim = context["adaptive_claim"]
        available = model.is_file()
        reason = spec.get("reason")
        if reason is None and not available:
            reason = f"Designated historical model unavailable ({model_state})"
        if reason is None and (not context["evidence"] or not context["adaptive_transcript"]):
            reason = "Historical evidence or transcript projection is incomplete"
        case = {
            **{key: value for key, value in spec.items() if key != "historical_files"},
            **context,
            "archive_instance_id": manifest["instance_id"],
            "source_session_id": run["run_id"],
            "model_hash": run["model_sha256"],
            "official_model_hash": manifest["original_sha256"],
            "canonical_model_hash": manifest["canonical_sha256"],
            "objective_sense": manifest["objective_sense"],
            "model_dimensions": {key: int(manifest[key]) for key in ("rows", "columns", "nonzeros")},
            "model": str(model) if available else None,
            "model_state": model_state,
            "decompressed_model_sha256": checksum(model, gzip.open) if available else None,
            "exact_semantics_support": support,
            "exact_semantics_detail": support_detail,
            "claim_kind": claim["type"],
            "bound": claim.get("value"),
            "run": reason is None,
            "reason": reason,
            "source": f"rift-reproducibility-v1.tar.gz {run['run_id']}",
            "artifact_fidelity": "Historical archive transcript projection and workspace subset",
        }
        cases.append(case)
        print(f"{name}: {model_state}, {support}; " + ("ready" if not reason else reason), flush=True)
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, default=ROOT / "rift-reproducibility-v1.tar.gz")
    parser.add_argument("--output", type=Path, default=ROOT / "tmp/proof-phase2-history")
    parser.add_argument("--model-dir", action="append", type=Path, default=[],
                        help="directory of official *.mps.gz or pre-reconstructed instance_NNNN.mps.gz; repeatable")
    parser.add_argument("--instance", action="append", default=[], help="official instance name; repeatable")
    parser.add_argument("--exact-checker", help="optional RIFT MIPLIB Checker executable")
    parser.add_argument("--export-timeout", type=int, default=150)
    parser.add_argument("--inventory", type=Path,
                        help="write compact model and evidence inventory without local replay paths")
    args = parser.parse_args()
    config = json.loads((HERE / "history.json").read_text(encoding="utf-8"))
    if checksum(args.archive) != config["archive_sha256"]:
        parser.error("Archive SHA-256 differs from the designated reproduction archive")
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    args.model_dir.append(args.output / "sources")
    with tarfile.open(args.archive, "r:gz") as archive:
        cases = build_inventory(archive, args, config)
    manifest_name = "history.materialized.json"
    if args.instance:
        manifest_name = "history." + ".".join(args.instance) + ".materialized.json"
    manifest_path = output_path(args.output, manifest_name)
    manifest_path.write_text(json.dumps({
        "schema_version": 1, "archive_sha256": config["archive_sha256"], "cases": cases,
    }, indent=2) + "\n", encoding="utf-8")
    if args.inventory:
        local_paths = {"model", "adaptive_workspace", "adaptive_transcript", "evidence"}
        checker = shutil.which(args.exact_checker) if args.exact_checker else None
        args.inventory.write_text(json.dumps({
            "schema_version": 1,
            "archive_sha256": config["archive_sha256"],
            "exact_checker_sha256": checksum(checker) if checker else None,
            "instances": [{key: value for key, value in case.items() if key not in local_paths}
                          for case in cases],
        }, indent=2) + "\n", encoding="utf-8")
    print(f"Replay manifest: {manifest_path}")


if __name__ == "__main__":
    main()
