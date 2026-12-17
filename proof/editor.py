#!/usr/bin/env python3
"""Adaptive only. Never load an editor snapshot in a host process."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from facts import fact_ids

lean = str(Path(os.environ["RIFT_LEAN_PREFIX"]) / "bin/lean")
args = sys.argv[1:]


def plain():
    os.execv(lean, [lean, *args])


def snapshot_stamp(path):
    # A failed write or a deleted .deps file must never select a partial snapshot.
    try:
        return [(st.st_size, st.st_mtime_ns) for st in
                (path.stat(), path.with_suffix(".deps").stat())]
    except FileNotFoundError:
        return None


def main():
    if len(args) != 1 or args[0].startswith("-") or not args[0].endswith(".lean"):
        plain()
    path = Path(args[0]).resolve(strict=True)
    marker = path.parent / ".rift/goal.json"
    header = json.loads(subprocess.check_output(
        [lean, "--deps-json", *args], stderr=subprocess.DEVNULL))["imports"][0]
    if header["errors"] or header["result"]["isModule"]:
        plain()
    modules = [e["module"] for e in header["result"]["imports"]]
    if path.name == "Solution.lean" and "Goal" in modules:
        current = Path(os.environ["RIFT_GOAL"]).parent
        if not current.is_symlink():
            sys.exit("No active proof goal. Check rift status --json.")
        target = int(os.readlink(current).removeprefix("issued-"))
        base = current.resolve(strict=True)
        native = path.parent / "Native.lean"
        try:
            ids = fact_ids(path.read_text())
        except ValueError as error:
            sys.exit(str(error))
        goal = dict(model=os.environ["RIFT_MODEL_ID"], target=target, facts=ids,
                    native=hashlib.sha256(native.read_bytes()).hexdigest() if native.is_file() else None)
        if ids or goal["native"]:
            previous = json.loads(marker.read_bytes()) if marker.exists() else {}
            if all(previous.get(k) == v for k, v in goal.items()):
                base = Path(previous["base"])
            else:
                cmd = [os.environ["RIFT_PROOF_CLIENT"], "proof", "verify", path.parent, "--draft"]
                draft = subprocess.run(cmd, stdout=subprocess.PIPE)
                if draft.returncode:
                    sys.exit(draft.returncode)
                result = json.loads(draft.stdout)
                if target != result["target"]:
                    sys.exit("Goal changed during compilation. Recheck Solution.lean.")
                base = Path(result["base"])
        goal["base"] = str(base)
        marker.parent.mkdir(exist_ok=True)
        marker.write_text(json.dumps(goal))
        os.environ["LEAN_PATH"] = str(base) + os.pathsep + os.environ["LEAN_PATH"]
    home = Path(os.environ["RIFT_LEAN_LIB"]).parent
    profile = json.loads((home / "profile.json").read_bytes())
    cursor = None
    if modules == ["Init", "Init"]:
        args.insert(0, f"--setup={home}/imports/setup.json")
        if not profile["header"] or not snapshot_stamp(home / "imports/header"):
            plain()
        extra = [f"--incr-load={home}/imports/header"]
    elif (profile["incremental"] and "Goal" in modules and marker.is_file()
          and path.name == "Solution.lean"
          and all(m in ("Goal", "Init") or m.startswith("Mathlib.") for m in modules)):
        key = hashlib.sha256(json.dumps([str(home), goal, header, os.environ["LEAN_PATH"]],
                                        sort_keys=True).encode()).hexdigest()
        editor = marker.parent
        lock = (editor / "editing.lock").open("a")
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        cursor = editor / "cursor"
        last = cursor.read_text() if cursor.exists() else ""
        old = ""
        for slot in ("a", "b"):
            stamp = snapshot_stamp(editor / slot)
            if stamp and last == json.dumps([key, slot, stamp]):
                old = slot
                break
        new = "b" if old == "a" else "a"
        for name in (new, new + ".deps"):
            (editor / name).unlink(missing_ok=True)
        extra = ([f"--incr-load={editor / old}"] if old else []) + [f"--incr-save={editor / new}"]
    else:
        plain()
    p = subprocess.run([lean, *extra, *args], capture_output=True, timeout=90)
    if p.returncode not in (0, 1) or (p.returncode and b"snapshot" in p.stderr.lower()):
        if cursor:
            cursor.unlink(missing_ok=True)
        plain()
    if cursor and (stamp := snapshot_stamp(editor / new)):
        cursor.write_text(json.dumps([key, new, stamp]))
    sys.stdout.buffer.write(p.stdout)
    sys.stderr.buffer.write(p.stderr)
    return p.returncode


try:
    sys.exit(main())
except (OSError, KeyError, ValueError, subprocess.SubprocessError, IndexError):
    plain()
