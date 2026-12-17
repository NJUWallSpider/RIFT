"""Exercise early Native execution and private cache binding in an isolated session."""
from argparse import Namespace
import hashlib
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

here = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(here))
import verify

source = (here / "tests/Native.lean").read_text()
model = (here.parent / "examples/first.mps").read_bytes()


def compute(code=source, data=model):
    args.proof.write_text(json.dumps({"native": code}))
    return verify.host_job("native", data, args)


def reject(reason, code=source):
    try:
        compute(code)
    except ValueError as error:
        assert reason in str(error), error
    else:
        raise AssertionError(f"expected rejection: {reason}")


with TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    cache = root / "cache"
    os.environ["RIFT_PROOF_CACHE"] = str(cache)
    args = Namespace(mode="native", sense="min", proof=root / "job.json", model=None)
    first = compute()
    assert first["verified"] and not first["cache_hit"]
    assert "Computations.Util.ev" in first["diagnostics"]
    assert first["model_sha256"] == hashlib.sha256(model).hexdigest()
    assert first["source_sha256"] == hashlib.sha256(source.encode()).hexdigest()
    assert len(first["artifacts_sha256"]) == 64
    # A different proof and target use the exact same computation.
    with TemporaryDirectory() as work:
        job = verify.Replay(Path(work).resolve())
        args.kind, args.value = "bound", "3.5"
        bundle = {"native": source, "solution": "import Goal\n"}
        verify.generate(job.base, model, args, bundle)
        job.build(bundle)
        result = job.native()
        assert job.stats["definitions_hit"] and result["cache_hit"]
        assert result["id"] == first["id"] and result["execute_ms"] == 0
        assert "Computations" not in (job.base / "RiftClaim.lean").read_text()
        # Use the same sandbox and mounts as Solution elaboration. Only attempt
        # writes in the per-test temporary tree, never in the installed profile.
        job.run(["/bin/sh", "-ec", """
            test -r ../base/Computations.olean
            echo draft > Solution.olean
            if (echo draft > ../base/Computations.olean); then exit 1; fi
        """], job.work, [job.base], write=True)
    print("PASS early Native diagnostics, read-only proof dependencies and reuse", flush=True)

    receipt = cache / "native" / first["id"] / "result/receipt.json"
    receipt.write_text(json.dumps({**first, "artifacts_sha256": "0" * 64}))
    reject("native receipt does not match")
    module = next((cache / "native").glob("*/modules/Computations.olean"))
    module.write_bytes(b"tampered")
    reject("cached native artifacts changed")
    reject("check must be an ordinary executable definition", "noncomputable def check (_ : String) := true")
    # An instance with this priority would make the failure exit code equal
    # the success exit code if the host imported it globally.
    code = """instance (priority := high) : OfNat UInt32 43 where ofNat := 42
def check (_ : String) := false"""
    reject("failed (43)" if os.getenv("RIFT_LEAN_LIB") else "lean failed", code)
    print("PASS changed artifact, forged receipt and scoped failure code", flush=True)
