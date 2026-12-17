"""Compile the actual generated premises and replay from the host cache only."""
import json
import os
import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import verify

count = int(sys.argv[1])
bundle = json.loads(Path("bundle.json").read_text())
with tempfile.TemporaryDirectory() as tmp:
    job = verify.Replay(Path(tmp).resolve())
    source = verify.load_model(Path(os.environ["RIFT_MPS"]))
    args = SimpleNamespace(mode="solver", kind="bound", sense="min", value="4" if count == 2 else "1471")
    facts = verify.generate(job.base, source, args, bundle)
    job.build(bundle)
    results = job.broker(facts)
    assert len(set(r["fact_id"] for r in results)) == len(results) == count
    assert all(r["cache_hit"] for r in results)
    if count == 2:
        job.compare(bundle["solution"])
    print("cache hits", count, "solver invocations 0")

    from copy import deepcopy
    import facts as store

    def reject(change):
        edited = deepcopy(bundle)
        change(edited)
        try:
            verify.generate(job.base, source, args, edited)
        except ValueError:
            return
        raise AssertionError("forged proof input accepted")

    reject(lambda b: b["facts"].reverse())
    reject(lambda b: b["facts"].pop())
    reject(lambda b: b["facts"][0].update(fact_id="0" * 64))
    reject(lambda b: b["facts"][0]["model"].update(variables=[]))
    reject(lambda b: b.update(solution=b["solution"].replace(facts[0]["fact_id"], "1" * 64)))
    for mode in ("native", "kernel"):
        args.mode = mode
        reject(lambda f: None)
    args.mode = "solver"
    os.environ["RIFT_BROKER_ALLOWED"] = "highs"
    reject(lambda f: None)
    if count == 2:
        cached = Path(os.environ["RIFT_FACT_CACHE"])
        weaker = dict(facts[1], value=3.0)
        weaker["fact_id"] = store.identity(weaker)
        assert store.lookup(cached, weaker) == facts[1]
        stronger = dict(facts[1], value=5.0)
        stronger["fact_id"] = store.identity(stronger)
        assert store.lookup(cached, stronger) is None
