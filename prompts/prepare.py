"""Prepare a single-model draft from the read-only original. No solver runs here."""
import argparse
import os
from pathlib import Path

import verift as v

parser = argparse.ArgumentParser()
parser.add_argument("out", type=Path)
target = parser.add_mutually_exclusive_group(required=True)
target.add_argument("--bound", help="exact original-direction integer or rational")
target.add_argument("--infeasible", action="store_true")
parser.add_argument("--lp", action="store_true", help="try a checked LP dual certificate")
args = parser.parse_args()
if args.infeasible and args.lp:
    parser.error("--lp requires --bound")
model = v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))
if args.infeasible:
    case = v.Case.infeasible_model(model)
    claim = v.Claim.infeasible()
else:
    case = v.Case.dual_bound(model, args.bound)
    claim = v.Claim.dual_bound(args.bound)
    if args.lp:
        case.bound(case.source, args.bound, solver="highs-lp-exact", name="relaxation")

out = args.out
out.mkdir()
with v.Session(state_dir=out/"draft", expected_inputs=v.ExpectedInputs(model),
               expected_claim=claim) as session:
    job = session.prepare(case)
    job.export_json(out/"case")
    (out/"Spec.lean").write_text(job.spec_text)
    print(job.goal_text)
    print("Obligations", job.obligations)
    solution = job.proof_skeleton()
    if args.lp:
        solution = """import Generated.Obligations
open Generated.Spec

theorem CertifiedRule.goal : Contract := by
  intro d h
  exact (show Generated.Obligations.Slot0 d from h)
"""
    v.LeanProof.from_sources({"Solution.lean": solution}).export(out/"proof")
