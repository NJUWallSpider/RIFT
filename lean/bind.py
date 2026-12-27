"""Host-only exact binding and isolated solve export. No code from a submission is imported into Python."""
from __future__ import annotations

import hashlib
import json
import os
import re
import resource
import stat
import subprocess
import sys
from contextlib import ExitStack, contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

TOOLS = Path(__file__).resolve().parent
IDENT = re.compile(r"[^\W\d][\w']*(?:\.[^\W\d][\w']*)*")
MAX_FILES = 1024


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def digest(path):
    with path.open("rb") as stream:
        h = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            h.update(chunk)
        return h.hexdigest()


def identity(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


def module_path(name):
    require(type(name) is str and IDENT.fullmatch(name) and len(name) <= 512,
            f"invalid Lean name {name!r}")
    return Path(*name.split("."))


def unpack(archive, source, lookup, roots):
    """The client sends module names and source text, never paths for the host to open."""
    files = {}
    with archive.open() as f:
        for line in f:
            name, body = json.loads(line)
            rel = module_path(name)
            require(type(body) is str and name not in files and len(files) < MAX_FILES,
                    f"invalid or duplicate source {name}")
            top = rel.parts[0]
            require(not any((root / top).exists() or (root / (top + ".olean")).exists()
                            for root in roots), f"cannot shadow installed module {top}")
            path = (source / rel).with_suffix(".lean")
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("x") as out:
                out.write(body)
            path.chmod(0o400)
            files[name] = digest(path)
            marker = (lookup / rel).with_suffix(".olean")
            marker.parent.mkdir(parents=True, exist_ok=True)
            marker.touch(exist_ok=False)
    return files


def sandbox(prefix, readable, writable, executable=None):
    """Fail closed when the platform cannot isolate Lean elaboration and execution."""
    if sys.platform == "darwin":
        profile = ['(version 1)', '(deny default)', '(import "dyld-support.sb")',
                   '(allow sysctl-read)',
                   '(allow process-fork)', '(allow signal (target self))',
                   '(allow file-read* (subpath "/System") (subpath "/usr/lib")'
                   ' (subpath "/private/var/db/dyld") (literal "/dev/null")'
                   ' (literal "/dev/urandom") (literal "/dev/random"))']
        for p in readable + ([writable] if writable else []):
            profile.append(f'(allow file-read-metadata file-test-existence (path-ancestors {json.dumps(str(p), ensure_ascii=False)}))')
        for p in readable:
            profile.append(f'(allow file-read* file-test-existence (subpath {json.dumps(str(p), ensure_ascii=False)}))')
        profile.append(f'(allow process-exec (subpath {json.dumps(str(prefix / "bin"))}))')
        if executable is not None:
            profile.append(f'(allow process-exec (literal {json.dumps(str(executable), ensure_ascii=False)}))')
        if writable:
            profile.append(f'(allow file-write* file-read* (subpath {json.dumps(str(writable))}))')
        return ["/usr/bin/sandbox-exec", "-p", "\n".join(profile)]
    bwrap = Path(os.environ.get("RIFT_BWRAP", "/usr/bin/bwrap"))
    require(sys.platform == "linux" and bwrap.is_absolute() and bwrap.is_file(),
            "model binding on Linux requires bubblewrap")
    args = [str(bwrap), "--unshare-all", "--die-with-parent", "--proc", "/proc",
            "--dev", "/dev", "--tmpfs", "/tmp"]
    for p in [Path("/lib"), Path("/lib64"), Path("/usr/lib"), Path("/etc/ld.so.cache"), *readable]:
        if p.exists():
            args.extend(["--ro-bind", str(p), str(p)])
    if writable:
        args.extend(["--bind", str(writable), str(writable)])
    return args


def limit():
    # Memory is shared across the solve. Inherit its resource policy here,
    # including any tighter limits already applied by the host.
    for key, value in [(resource.RLIMIT_CPU, 300), (resource.RLIMIT_FSIZE, 2 << 30),
                       (resource.RLIMIT_CORE, 0)]:
        _, hard = resource.getrlimit(key)
        cap = value if hard == resource.RLIM_INFINITY else min(hard, value)
        resource.setrlimit(key, (cap, cap))


def native_exporter():
    binary = Path(os.environ.get("RIFT_EXPORT_BIN", ""))
    require(binary.is_absolute() and binary.is_file() and os.access(binary, os.X_OK),
            f"missing or non-executable native rift-export at {binary}, run rift setup")
    return binary.resolve(strict=True)


@contextmanager
def lean_job(prefix, roots, source, artifacts, args, *, writable=None, output=None,
             serve=False, waiting=False, threads=None, native=None):
    with ExitStack() as scope:
        scratch = None
        if native:
            # Only the isolated exporter can populate or load this directory.
            scratch = Path(scope.enter_context(TemporaryDirectory(dir=writable or Path.cwd())))
            writable = writable or scratch
        readable = [prefix, *roots, source, artifacts]
        if native:
            readable.append(native)
        cmd = sandbox(prefix, readable, writable, native)
        threads = str(threads or min(2, int(os.environ.get("LEAN_NUM_THREADS", "2"))))
        if native:
            cmd += [str(native), *args]
        else:
            cmd += [str(prefix / "bin/lean"), "-s", "131072", "-j", threads, *args]
        env = {"LEAN_PATH": os.pathsep.join(map(str, [*roots, artifacts])),
               "LEAN_SYSROOT": str(prefix),
               "PATH": str(prefix / "bin"), "LANG": "en_US.UTF-8", "LEAN_NUM_THREADS": threads}
        # Keep Lean's temporary files (including bv_decide certificates) inside the sandbox.
        if writable:
            env["TMPDIR"] = str(writable)
        if scratch:
            env["RIFT_NATIVE_TMP"] = str(scratch)
        yield scope.enter_context(_launch(cmd, env, source, scratch, output, serve, waiting))


@contextmanager
def _launch(cmd, env, source, scratch, output, serve, waiting):
    if serve:
        limit()
        os.execve(cmd[0], cmd, env)
    with (Path.cwd() / "compile.log").open("ab") as log:
        start = log.tell()
        with subprocess.Popen(cmd, cwd=source, env=env, preexec_fn=limit,
                              stdin=subprocess.PIPE if waiting else subprocess.DEVNULL,
                              stdout=output or log, stderr=log) as result:
            def finish(args=None):
                ready = (json.dumps(args) + "\n").encode() if waiting else None
                result.communicate(input=ready, timeout=360)
                if result.returncode:
                    with Path("compile.log").open("rb") as errors:
                        errors.seek(0, os.SEEK_END)
                        errors.seek(max(start, errors.tell() - 2400))
                        detail = errors.read().decode(errors="replace")
                    raise ValueError(f"Lean exited {result.returncode}. {detail}")
                if scratch:
                    require((scratch / "loaded").is_file(), "native model was not loaded")
            try:
                yield finish
            finally:
                if result.poll() is None:
                    result.kill()


def run_lean(*args, **kwargs):
    with lean_job(*args, **kwargs) as finish:
        return finish()


def mathlib_lib(roots):
    return next(p for p in roots if (p / "Mathlib/Tactic/Linarith.olean").is_file())


def rebuild(prefix, roots, source, lookup, built, files, module, threads):
    compiled = {}
    visiting = set()
    if (TOOLS / "import-requests").is_dir():
        # Load only the host-staged helper, never a module from the model.
        import runpy
        request = runpy.run_path(str(TOOLS / "mathlib_cache.py"))["request_missing"]
        lib = mathlib_lib(roots)
    else:
        request = None

    def visit(name):
        if name in compiled:
            return
        require(name in files, f"missing Lean source for {name}")
        require(name not in visiting, f"cyclic import {name}")
        visiting.add(name)
        rel = module_path(name)
        file = str(rel.with_suffix(".lean"))
        with Path("imports.txt").open("w+") as out:
            run_lean(prefix, roots, source, lookup, ["--deps", file], output=out, threads=threads)
            out.seek(0)
            deps = [Path(row.rstrip("\n")) for row in out]
        if request:
            request(deps, lib)
        for path in deps:
            if path.is_relative_to(lookup):
                visit(".".join(path.relative_to(lookup).with_suffix("").parts))
            else:
                require(any(path.is_relative_to(root) for root in roots),
                        f"unknown import {path}")
        # No workspace .olean, shared object, or stale compilation output is loaded.
        with TemporaryDirectory(dir=Path.cwd()) as temp:
            tmp = Path(temp)
            obj = tmp / "Module.olean"
            run_lean(prefix, roots, source, built, ["-o", str(obj), file],
                     writable=tmp, threads=threads)
            require(obj.is_file(), f"missing compiler output for {name}")
            dest = built / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            for ext in (".olean", ".olean.private", ".olean.server", ".ir", ".ir.sig"):
                artifact = obj.with_suffix(ext)
                if artifact.exists():
                    require(stat.S_ISREG(artifact.lstat().st_mode) and artifact.stat().st_nlink == 1,
                            "invalid compiler output")
                    artifact.chmod(0o400)
                    artifact.rename(dest.with_suffix(ext))
        visiting.remove(name)
        compiled[name] = files[name]
    visit(module)
    return compiled


def bind(original, receipt, submission):
    binary = native_exporter()
    receipt["exporter"] = "native"
    receipt["exact_original_hash"] = digest(original)
    prefix = Path(os.environ["RIFT_LEAN_PREFIX"]).resolve(strict=True)
    roots = [Path(p).resolve(strict=True) for p in os.environ["LEAN_PATH"].split(os.pathsep)
             if p and Path(p).is_absolute()]
    require(prefix / "lib/lean" in roots, "missing trusted Lean root")
    version = subprocess.check_output([prefix / "bin/lean", "--version"], timeout=15, text=True)
    receipt["lean_version"] = version.strip()
    expected = receipt["toolchain"].split(":v")[-1]
    require(version.startswith(f"Lean (version {expected},"), f"unexpected toolchain: {version}")
    mathlib = mathlib_lib(roots).parents[3]
    receipt["mathlib_revision_source"] = "lake-manifest"
    if (mathlib / ".git").exists():
        revision = subprocess.check_output(
            ["git", "-C", mathlib, "rev-parse", "HEAD"], timeout=15, text=True).strip()
        receipt["mathlib_revision_source"] = "git"
        require(revision == receipt["mathlib_revision"], f"unexpected Mathlib revision: {revision}")
    source, lookup, built = [Path.cwd() / s for s in ("source", "lookup", "built")]
    for p in (source, lookup, built):
        p.mkdir()
    budget = int(os.environ.get("LEAN_NUM_THREADS", "2"))
    expanded = Path("expanded.jsonl")
    with ExitStack() as scope:
        out = scope.enter_context(expanded.open("xb"))
        export = None
        if budget > 1:
            export = scope.enter_context(lean_job(prefix, roots, source, built,
                ["--wait"], native=binary, output=out, waiting=True, threads=1))
        # Only the host can write this pipe. No agent source is available to
        # either sandbox before the controller receives the frozen archive.
        if submission is None:
            archive, module, decl, revision, snapshot = json.loads(input())
            receipt.update(revision=revision, snapshot=snapshot)
        else:
            archive, module, decl = submission
        receipt.update(module=module, declaration_name=decl, model_snapshot_hash=digest(Path(archive)))
        module_path(module)
        module_path(decl)
        files = unpack(Path(archive), source, lookup, roots)
        compiled = rebuild(prefix, roots, source, lookup, built, files, module,
                           min(2, max(1, budget - 1)))
        receipt["dependencies"] = compiled
        receipt["model_decl_identity"] = identity({k: receipt[k] for k in (
            "toolchain", "lean_version", "mathlib_revision", "library_manifest_hash",
            "declaration_name", "module", "dependencies")})
        args = [module, decl, *compiled]
        if export:
            export(args)
        else:
            run_lean(prefix, roots, source, built, args, native=binary, output=out, threads=1)
    receipt["model_execution"] = "native"
    receipt["expanded_exact_hash"] = digest(expanded)
    # Run inside the managed binding process group so cancellation also stops
    # large comparisons. Only the host supplies these paths and the executable.
    rift = os.environ.get("RIFT_COMPARATOR", TOOLS / "bin/rift")
    match = subprocess.run([rift, "model", "compare", original, expanded],
                           stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=360)
    require(match.returncode == 0, match.stderr.strip() or f"comparison exited {match.returncode}")
    receipt.update(json.loads(match.stdout))


if __name__ == "__main__":
    if sys.argv[1] in ("--solve", "--serve"):
        home = Path.cwd()
        roots = [Path(p).resolve(strict=True) for p in os.environ["LEAN_PATH"].split(os.pathsep)
                 if p and Path(p).is_absolute()]
        run_lean(Path(os.environ["RIFT_LEAN_PREFIX"]).resolve(strict=True), roots, home, home,
                 sys.argv[1:], native=native_exporter(), writable=home / "exports",
                 serve=sys.argv[1] == "--serve")
        sys.exit(0)
    prepared = sys.argv[1] == "--prepare"
    reference = sys.argv[-1]
    receipt = {"version": 1, "session_id": os.environ["RIFT_SESSION_ID"],
               "original_mps_hash": os.environ["RIFT_MODEL_ID"],
               "revision": int(os.environ.get("RIFT_BINDING_REVISION", "0")),
               "snapshot": os.environ.get("RIFT_SOURCE_SNAPSHOT"),
               "toolchain": os.environ["RIFT_TOOLCHAIN"],
               "mathlib_revision": os.environ["RIFT_MATHLIB_REVISION"],
               "library_manifest_hash": os.environ["RIFT_LIBRARY_HASH"],
               "validation_method": "exact-rational-v1"}
    try:
        bind(Path(reference), receipt, None if prepared else sys.argv[1:-1])
        receipt["verdict"] = "passed"
        print(f"PASS: {receipt['columns']} columns, {receipt['rows']} rows")
    except Exception as error:
        receipt.update(verdict="failed", detail=str(error)[:3000])
        print("FAIL:", receipt["detail"])
        sys.exit(1)
    finally:
        Path("receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n")
