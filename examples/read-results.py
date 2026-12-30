"""Summarize trusted saved RIFT results. The target is a fraction (0.0001 = 0.01%)."""
import argparse
import json
from pathlib import Path


def summarize(path, target):
    r = json.loads(path.read_bytes())
    if r.get("schema_version") not in (3, 4):
        raise ValueError(f"Unsupported result version in {path}")
    trust = r["termination"]["trust"]
    feasible = r.get("primal_trust") == "miplib_verified" and r.get("solution_hash") is not None
    decision = trust in ("lean_replayed", "solver_reported")
    gap = r.get("relative_gap")
    supported = r.get("dual_trust") in ("lean_replayed", "solver_reported")
    return {
        "id": r["session_id"], "status": r["status"], "decision": trust,
        "no_verify": r.get("no_verify"), "checked_solution": feasible,
        "objective": r.get("primal_bound") if feasible else None,
        "dual_trust": r.get("dual_trust"), "gap": gap if supported else None,
        "target_gap": target,
        "target_met": feasible and decision and r["status"] == "optimal"
                      and supported and gap is not None and gap <= target,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target-gap", type=float, required=True)
    parser.add_argument("files", type=Path, nargs="+")
    args = parser.parse_args()
    for file in args.files:
        print(json.dumps(summarize(file, args.target_gap)))
