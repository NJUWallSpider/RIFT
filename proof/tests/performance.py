"""Measure two independent proof submissions in a new private session.

Usage: python3 proof/tests/performance.py model.mps.gz [proof-folder]
Default challenge: the objective is nonnegative. Optional proof-folder must
establish the same bound. Run against an installed profile, outside Adaptive.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import shutil
import tempfile
import time

def usage_of(child):
    # Linux namespace launchers may omit descendant usage in wait4. Sample
    # only this process tree, counting each PID's own CPU time once.
    if sys.platform != "linux":
        _, status, usage = os.wait4(child.pid, 0)
        return status, usage.ru_utime + usage.ru_stime, usage.ru_maxrss / 2**20
    ticks, peak = {}, 0
    while True:
        pid, status, _ = os.wait4(child.pid, os.WNOHANG)
        if pid:
            return status, sum(ticks.values()) / os.sysconf("SC_CLK_TCK"), peak * os.sysconf("SC_PAGE_SIZE") / 2**20
        queue, seen = [str(child.pid)], set()
        while queue:
            current = queue.pop()
            if current in seen:
                continue
            seen.add(current)
            proc = Path("/proc") / current
            try:
                stat = (proc / "stat").read_text().rsplit(")", 1)[1].split()
                ticks[current] = int(stat[11]) + int(stat[12])
                peak = max(peak, int(stat[21]))
                for children in proc.glob("task/*/children"):
                    queue.extend(children.read_text().split())
            except OSError:
                continue
        time.sleep(.1)


here = Path(__file__).resolve().parents[1]
model = Path(sys.argv[1]).resolve()
folder = Path(sys.argv[2]) if len(sys.argv) > 2 else here / "examples/nonnegative"
with tempfile.TemporaryDirectory() as tmp:
    frozen = Path(tmp) / "verifier"
    frozen.mkdir()
    for ext in ("*.lean", "*.py", "comparator.json"):
        for file in here.glob(ext):
            shutil.copyfile(file, frozen / file.name)
    here = frozen
    bundle = json.loads(subprocess.check_output(
        ["python3", "-I", "-S", here / "verify.py", "pack", folder]))
    path = Path(tmp) / "proof.json"
    for trial in range(2):
        if trial:
            bundle["solution"] += "\n-- edit only the proof\n"
        path.write_text(json.dumps(bundle))
        start = time.monotonic()
        with tempfile.TemporaryFile() as out:
            child = subprocess.Popen(
                ["python3", "-I", "-S", here / "verify.py", "verify", path, "--offline",
                 "--kind", "bound", "--value", "0", "--model", model],
                env=dict(os.environ, RIFT_PROOF_CACHE=tmp + "/cache"), stdout=out)
            status, cpu, peak = usage_of(child)
            child.returncode = os.waitstatus_to_exitcode(status)
            if child.returncode:
                sys.exit("verification failed")
            out.seek(0)
            result = json.load(out)
        native, stages = result["native"], result["stages"]
        assert native["cache_hit"] == stages["target_hit"] == stages["challenge_hit"] == bool(trial)
        print(json.dumps(dict(model=model.name, trial=trial, elapsed_s=round(time.monotonic()-start, 3),
                              cpu_s=round(cpu, 3),
                              max_rss_mib=round(peak),
                              native=native, stages=stages)), flush=True)
