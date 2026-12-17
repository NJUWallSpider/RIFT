"""Run after cargo build -p rift and configuring the proof environment."""
import gzip
import json
import subprocess
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[2]
cli = [root / "target/debug/rift", "proof"]
folder = root / "proof/examples"
original = root / "examples/first.mps"
import sys
sys.path.insert(0, str(root / "proof"))
import verify
one = verify.pack(folder / "first")


def test(label, bundle, accept=None, *, model=original, goal="optimal", value="4", mode="native"):
    args = [*cli, "verify", bundle, "--model", model, "--kind", goal, "--mode", mode]
    if value:
        args += ["--value", value]
    run = subprocess.run(args, capture_output=True, text=True, timeout=180)
    if accept:
        assert run.returncode == 0, (label, run.stderr)
        assert json.loads(run.stdout)["path"] == accept
    else:
        assert run.returncode == 1 and "RIFT proof rejected:" in run.stderr, (label, run)
    print("PASS", label, flush=True)


with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp)
    packed = tmp / "evidence.json"
    packed.write_text(json.dumps(one))
    changed = tmp / "changed.mps"
    changed.write_text(original.read_text().replace("RHS1 DEMAND 3", "RHS1 DEMAND 2"))
    zipped = tmp / "first.mps.gz"
    zipped.write_bytes(gzip.compress(original.read_bytes()))
    test("gzip and exact decimal", packed, "native", model=zipped, value="4.0000")
    test("changed input", packed, model=changed)
    test("changed claim below binary64 resolution", packed, value="4.00000000000000000001")
    test("native disabled", packed, mode="kernel")
    for label, submission in [
        ("text log", "solver said optimal"),
        ("false native", {"native": "def check (_ : String) := false", "solution": "import Generated"}),
        ("axiom injection", {"solution": "import Generated\naxiom forged : Contract\ntheorem RiftProof.goal : Contract := forged"}),
        ("native forgery", {"solution": "import Generated\naxiom binding._native.native_decide.ax_1_1 : Contract\ntheorem RiftProof.goal : Contract := binding._native.native_decide.ax_1_1"}),
        ("wrong goal", {"solution": "import Generated\ntheorem RiftProof.goal : True := trivial"}),
        ("sorry", {"solution": "import Generated\ntheorem RiftProof.goal : Contract := by sorry"}),
        ("modified native", {**one, "native": "axiom check : String → Bool"}),
    ]:
        packed.write_text(json.dumps(submission))
        test(label, packed)
    test("kernel", folder / "kernel", "kernel", mode="kernel")
    solver = folder / "solver"
    solution = Path(__file__).with_name("LegacyMPS.lean").read_text()
    for backend in ["cp-sat", "highs"]:
        fact = {"backend": backend, "mps": "@original"}
        packed.write_text(json.dumps({"solution": solution, "facts": [fact]}))
        opts = dict(goal="infeasible", value=None, mode="solver")
        test(backend, packed, "solver", model=solver / "model.mps", **opts)
        test(backend + " rejects feasible model", packed, **opts)
