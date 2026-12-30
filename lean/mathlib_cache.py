"""On-demand Mathlib imports. Only the host owns the package tree and the build lock."""
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import uuid

TOOLS = Path(__file__).resolve().parent
REQUESTS = TOOLS / "import-requests"
REPLIES = TOOLS / "import-replies"
PENDING = TOOLS / "import-pending"
MODULE = re.compile(r"Mathlib(?:\.[^\W\d][\w']*)*")
LIB = Path(".lake/build/lib/lean")


def ready(path):
    # Lake publishes its trace last. A cancelled build may have left a partial file.
    return path.is_file() and path.with_suffix(".trace").is_file()


def request_missing(deps, lib):
    """Use Lean's own import parser for files, generated models and stdin."""
    for path in deps:
        if not path.is_relative_to(lib) or path.suffix != ".olean" or ready(path):
            continue
        name = ".".join(path.relative_to(lib).with_suffix("").parts)
        if len(os.fsencode(name)) > 210 or not MODULE.fullmatch(name):
            continue
        key = uuid.uuid4().hex
        reply = REPLIES / key
        print(f"RIFT: preparing {name} locally", file=sys.stderr, flush=True)
        (REQUESTS / f"{key}-{name}").touch(exist_ok=False)
        deadline = time.monotonic() + 3600
        while not reply.exists():
            if time.monotonic() >= deadline:
                raise RuntimeError(f"timed out waiting for {name}")
            time.sleep(0.1)
        if error := reply.read_text():
            raise RuntimeError(error)


def agent(args):
    lean = Path(os.environ["RIFT_LEAN_PREFIX"]) / "bin/lean"
    lib = Path(os.environ["MATHLIB_SRC"]) / LIB
    # Do not execute the user's command twice. --deps only reads the header.
    source = next((a for a in args if a.endswith(".lean") and not a.startswith("-")), None)
    stdin = "--stdin" in args
    if (source or stdin) and "--deps" not in args and "--server" not in args:
        data = sys.stdin.buffer.read() if stdin else None
        deps = subprocess.run([lean, "--deps", "--stdin" if stdin else source], input=data,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        request_missing(map(Path, os.fsdecode(deps.stdout).splitlines()), lib)
        if stdin:
            return subprocess.run([lean, *args], input=data).returncode
    os.execv(lean, [str(lean), *args])


def source_path(package, name):
    if len(os.fsencode(name)) > 210 or not MODULE.fullmatch(name):
        return None
    rel = Path(*name.split("."))
    source = package / rel.with_suffix(".lean")
    if not source.is_file() or source.resolve() != source:
        return None
    return rel


def offline_command(project, prefix, name):
    # Use only the installed toolchain, pinned project and original sources.
    lake = [str(prefix / "bin/lake"), "--no-cache", "build", "+" + name]
    if sys.platform == "darwin":
        return ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)", *lake]
    return [os.environ.get("RIFT_BWRAP", "/usr/bin/bwrap"), "--unshare-net",
            "--die-with-parent", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc",
            "--bind", str(project), str(project), "--", *lake]


def progress(stage=None, name=None):
    """One host-owned, best-effort status file for this run's display."""
    path = TOOLS / "import-progress.json"
    try:
        if stage is None:
            path.unlink(missing_ok=True)
        else:
            temp = path.with_suffix(".tmp")
            temp.write_text(json.dumps({"stage": stage, "module": name}, ensure_ascii=False),
                            encoding="utf-8")
            temp.replace(path)
    except OSError:
        pass  # Diagnostics must never block or fail a build.


def build(project, prefix, name):
    package = project / ".lake/packages/mathlib"
    rel = source_path(package, name)
    if rel is None:
        return f"unknown pinned Mathlib module {name}"
    pending = PENDING / name
    pending.touch()
    progress('queued', name)
    with (project / ".rift-import.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        target = package / LIB / rel.with_suffix(".olean")
        if not ready(target):
            env = {"PATH": f"{prefix}/bin:/usr/bin:/bin", "HOME": str(project),
                   "LEAN_NUM_THREADS": os.environ["LEAN_NUM_THREADS"],
                   "TMPDIR": str(project / ".lake"),
                   "MATHLIB_NO_CACHE_ON_UPDATE": "1", "GIT_ALLOW_PROTOCOL": "",
                   "LANG": "en_US.UTF-8"}
            progress('building', name)
            status = subprocess.run(offline_command(project, prefix, name), cwd=project, env=env,
                                    stdin=subprocess.DEVNULL)
            if status.returncode or not ready(target):
                return f"offline build failed for {name}, see tools/imports.log"
        pending.unlink(missing_ok=True)
    return ""


def serve(project, prefix):
    while True:
        for entry in REQUESTS.iterdir():
            key, _, name = entry.name.partition("-")
            if not re.fullmatch("[0-9a-f]{32}", key) or not MODULE.fullmatch(name):
                continue
            # The name is the only input. Never open agent files or follow links.
            try:
                entry.unlink()
            except OSError:
                continue
            try:
                result = build(project, prefix, name)
            except Exception as error:
                result = str(error)
            finally:
                progress()
            tmp = REPLIES / (key + ".tmp")
            tmp.write_text(result, errors="replace")
            tmp.replace(REPLIES / key)
        time.sleep(0.1)


def finish(project, prefix):
    # Called by the host only after the solve has stopped and results are durable.
    package = project / ".lake/packages/mathlib"
    with (project / ".rift-import.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        missing = {}
        for marker in PENDING.iterdir():
            rel = source_path(package, marker.name)
            if rel is None:
                continue
            target = package / LIB / rel.with_suffix(".olean")
            if ready(target):
                marker.unlink(missing_ok=True)
            else:
                missing[marker.name] = target
        # cache get with no arguments would fetch the entire library.
        if missing:
            env = dict(os.environ, PATH=f"{prefix}/bin:" + os.environ["PATH"],
                       MATHLIB_NO_CACHE_ON_UPDATE="1")
            env.pop("LEAN_PATH", None)
            env.pop("LEAN_SYSROOT", None)
            subprocess.run([prefix / "bin/lake", "exe", "cache", "get", *missing],
                           cwd=project, env=env, check=True)
            for name, target in missing.items():
                if ready(target):
                    (PENDING / name).unlink(missing_ok=True)


if __name__ == "__main__":
    if sys.argv[1] == "agent":
        try:
            sys.exit(agent(sys.argv[2:]))
        except RuntimeError as exc:
            sys.exit(str(exc))
    action = {"serve": serve, "finish": finish}[sys.argv[1]]
    action(Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve())
