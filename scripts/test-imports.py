#!/usr/bin/env python3
"""Exercise Mathlib progress with a real file lock and a local Lake stand-in."""
import fcntl
import importlib.util
import json
import os
import subprocess
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch

SOURCE = Path(__file__).resolve().parents[1] / "lean/mathlib_cache.py"
spec = importlib.util.spec_from_file_location("cache", SOURCE)
cache = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cache)


def exercise(root, succeeds):
    project = root / "project"
    package = project / ".lake/packages/mathlib"
    module = "Mathlib.Data.Test"
    name = Path("Mathlib/Data/Test")
    source = package / name.with_suffix(".lean")
    source.parent.mkdir(parents=True)
    source.touch()
    target = package / cache.LIB / name.with_suffix(".olean")
    target.parent.mkdir(parents=True)
    status = root / "import-progress.json"
    cache.TOOLS = root
    for attr in ["PENDING", "REQUESTS", "REPLIES"]:
        setattr(cache, attr, root / attr)
        (root / attr).mkdir()
    key = "f" * 32
    (cache.REQUESTS / f"{key}-{module}").touch()

    def expect(stage):
        assert json.loads(status.read_bytes()) == {"stage": stage, "module": module}

    def build(argv, **kwargs):
        expect("building")
        if succeeds:
            target.touch()
            target.with_suffix(".trace").touch()
        return subprocess.CompletedProcess(argv, 0 if succeeds else 1)

    class Stop(Exception):
        pass

    def serve_once():
        try:
            cache.serve(project, root)
        except Stop:
            pass

    sleep = time.sleep
    with (project / ".rift-import.lock").open("a") as lock, \
            patch.dict(os.environ, LEAN_NUM_THREADS="1"), \
            patch.object(cache.subprocess, "run", build), \
            patch.object(cache.time, "sleep", side_effect=Stop), \
            ThreadPoolExecutor(max_workers=1) as pool:
        fcntl.flock(lock, fcntl.LOCK_EX)
        task = pool.submit(serve_once)
        try:
            deadline = time.monotonic() + 5
            while not status.exists() and time.monotonic() < deadline:
                sleep(0.01)
            expect("queued")
        finally:
            fcntl.flock(lock, fcntl.LOCK_UN)
        task.result(timeout=10)
    assert not status.exists()
    assert (cache.PENDING / module).exists() != succeeds
    message = (cache.REPLIES / key).read_text()
    if succeeds:
        assert message == "", message
    else:
        assert "offline build failed" in message, message


if __name__ == "__main__":
    for success in [True, False]:
        with tempfile.TemporaryDirectory() as tmp:
            exercise(Path(tmp).resolve(), success)
    print("Mathlib lock, build, failure and progress cleanup passed")
