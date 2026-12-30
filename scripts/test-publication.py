#!/usr/bin/env python3
"""Check publication order with the built Lean workspace and a local cache stub."""
import argparse
import fcntl
import json
import os
import select
import subprocess
import tempfile
import time
from pathlib import Path

from solve_fixture import fixture

# Only the temporary run is writable. Never start Lake or update the shared cache.
STUB = """
import fcntl, os, sys, time
from pathlib import Path
here = Path(__file__).parent
assert sys.argv[1] == "finish"
(here / "entered").touch()
with (here / "lock").open("r") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
if os.environ["STUB"] in ("timeout", "interrupt"):
    time.sleep(240)
sys.exit(1 if os.environ["STUB"] == "failure" else 0)
"""


def check(bins, fmt, mode):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        model, env = fixture(root, bins, "export_gate")
        project = Path(os.environ["RIFT_MATHLIB_PACKAGES"]).resolve().parent.parent
        (root / "lean").mkdir()
        (root / "lean/4.36.0").symlink_to(project)
        env.update(RIFT_LEAN_PREFIX=os.environ["RIFT_LEAN_PREFIX"], STUB=mode)
        if mode != "disabled":
            del env["RIFT_MATHLIB_POSTFETCH"]
        args = [bins / "rift", "solve", model, "--no-verify", "--no-tui", "--no-observer",
                "--time-limit", "30", "--language", "en", "--format", fmt]
        start = time.monotonic()
        wall_ns = time.time_ns()
        proc = subprocess.Popen(args, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        out = bytearray()

        def wait(test, label):
            deadline = time.monotonic() + 15
            while not test():
                if time.monotonic() > deadline:
                    raise AssertionError(f"timed out waiting for {label}")
                if select.select([proc.stdout], [], [], 0.02)[0]:
                    data = os.read(proc.stdout.fileno(), 65536)
                    if not data:
                        raise AssertionError(f"unexpected exit at {label}: {proc.stderr.read()}")
                    out.extend(data)

        try:
            wait(lambda: list(root.glob("runs/*/baseline/ready")), "fixture worker")
            run, = (root / "runs").iterdir()
            result = run / "result.json"
            tools = run / "tools"
            pending = tools / "import-pending"
            pending.mkdir(parents=True, exist_ok=True)
            if mode != "empty":
                (pending / "Mathlib.Data.Test").touch()
            (tools / "mathlib_cache.py").write_text(STUB)
            refresh = mode not in ("empty", "disabled")
            with (tools / "lock").open("w") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                (run / "baseline/continue").touch()
                if refresh:
                    # Record first complete stdout independently of cache startup time.
                    wait(lambda: complete(out, fmt, run), "complete stdout")
                    visible = time.monotonic() - start
                    assert result.is_file() and proc.poll() is None
                    wait(lambda: (tools / "entered").is_file(), "postfetch")
                    time.sleep(0.3)
                    assert proc.poll() is None
                fcntl.flock(lock, fcntl.LOCK_UN)
            if mode == "interrupt":
                proc.terminate()
            rest, err = proc.communicate(timeout=140 if mode == "timeout" else 10)
            elapsed = time.monotonic() - start
            out.extend(rest)
            assert proc.returncode == 0, err
            assert (tools / "entered").exists() == refresh
            assert (b"RIFT_MATHLIB_POSTFETCH=0" in err) == refresh, err
            assert (b"result is unchanged" in err) == (mode in ("failure", "timeout")), err
            assert complete(out, fmt, run), out[-500:]
            saved = json.loads(result.read_bytes())
            assert saved["status"] == "optimal" and saved["primal_bound"] == 4
            if mode == "timeout":
                assert b"timed out" in err and elapsed >= 120, err
            if refresh:
                disk = (result.stat().st_mtime_ns - wall_ns) / 1e6
                print(f"{fmt} {mode} · decision {saved['termination']['elapsed_ms']} ms (solve clock), "
                      f"disk mtime {disk:.1f}, complete stdout {visible*1000:.1f}, "
                      f"exit {elapsed*1000:.1f} ms (process clock)", flush=True)
            else:
                print(f"{fmt} {mode} · no refresh", flush=True)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()


def complete(data, fmt, run):
    result = run / "result.json"
    if not result.is_file() or not data.endswith(b"\n"):
        return False
    if fmt == "text":
        return f"rift runs show {run.name}\n".encode() in data
    if fmt == "jsonl":
        events = [json.loads(line) for line in data.splitlines()]
        terminal = [e["result"] for e in events if e["type"] == "session_finished"]
        return terminal == [json.loads(result.read_bytes())]
    try:
        return json.loads(data) == json.loads(result.read_bytes())
    except json.JSONDecodeError:
        return False


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path)
    parser.add_argument("--timeout", action="store_true", help="also exercise the full 120 s cutoff")
    args = parser.parse_args()
    for fmt in ("text", "json", "jsonl"):
        check(args.binaries.resolve(), fmt, "lock")
    for mode in ("failure", "interrupt", "empty", "disabled"):
        check(args.binaries.resolve(), "json", mode)
    if args.timeout:
        check(args.binaries.resolve(), "json", "timeout")
