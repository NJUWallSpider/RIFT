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
from fractions import Fraction
from functools import lru_cache
from pathlib import Path
from tempfile import TemporaryDirectory

TOOLS = Path(__file__).resolve().parent
IDENT = re.compile(r"[^\W\d][\w']*(?:\.[^\W\d][\w']*)*")
RATIONAL = re.compile(r"-?[0-9]+(?:/[1-9][0-9]*)?")
CONTROL = re.compile(r"[\x00-\x1f\x7f]")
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


@lru_cache(maxsize=100000)
def rational(text):
    if type(text) is not str or not RATIONAL.fullmatch(text):
        raise ValueError(f"expected exact fraction, got {text!r}")
    num, _, den = text.partition("/")
    return int(num) if not den or den == "1" else Fraction(int(num), int(den))


def bound(text):
    return None if text is None else rational(text)


def valid_name(name):
    return type(name) is str and name and not CONTROL.search(name)


def record(stream, tag, size):
    fields = json.loads(next(stream, "null"))
    require(type(fields) is list and len(fields) == size and fields[0] == tag,
            f"expected {tag} record of length {size}")
    return fields[1:]


def terms(pairs, names):
    require(type(pairs) is list, "missing terms")
    result = {}
    for pair in pairs:
        require(type(pair) is list and len(pair) == 2, "malformed term")
        i, q = pair
        if type(i) is not int or not 0 <= i < len(names):
            raise ValueError(f"invalid column index {i}")
        key = names[i]
        if key in result:
            raise ValueError(f"duplicate term for column {key}")
        result[key] = rational(q)
        if not result[key]:
            raise ValueError(f"zero term for column {key}")
    return result


def read_linear(stream):
    version, sense, offset, n, m = record(stream, "rift-linear", 6)
    require(type(version) is int and version == 1, "unsupported model version")
    require(sense in ("min", "max") and type(n) is int and type(m) is int and n >= 0 and m >= 0,
            "invalid objective sense or model dimensions")
    columns = {}
    for _ in range(n):
        name, kind, lo, hi = record(stream, "c", 5)
        require(valid_name(name) and name not in columns, f"invalid or duplicate column {name}")
        require(kind in ("real", "int"), f"unsupported domain for column {name}")
        columns[name] = (kind, bound(lo), bound(hi))
    names = list(columns)
    costs = terms(record(stream, "o", 2)[0], names)

    def rows():
        for _ in range(m):
            name, relation, rhs, pairs = record(stream, "r", 5)
            require(valid_name(name) and relation in ("E", "G", "L"), f"invalid row {name}")
            yield name, (relation, rational(rhs), terms(pairs, names))
        require(stream.read(1) == "", "unexpected trailing records")
    return (sense, rational(offset)), columns, costs, rows()


def compare(original, expanded):
    """Hold original rows once. Consume the second stream row by row, in any order."""
    with original.open() as a, expanded.open() as b:
        obj, columns, costs, expected = read_linear(a)
        other, actual, weights, submitted = read_linear(b)
        require(obj == other, f"objective sense/offset: MPS={obj}, Lean={other}")
        order = {name: i for i, name in enumerate(columns)}
        for key, value in columns.items():
            require(key in actual, f"missing column {key}")
            if actual[key] != value:
                raise ValueError(f"column {key} domain: MPS={value}, Lean={actual[key]}")
            if costs.get(key, 0) != weights.get(key, 0):
                raise ValueError(f"column {key} objective: MPS={costs.get(key, 0)}, Lean={weights.get(key, 0)}")
        for key in actual:
            require(key in columns, f"extra column {key}")
        rows = {}
        for key, value in expected:
            require(key not in rows, f"duplicate original row {key}")
            rows[key] = value
        count = len(rows)
        for key, (op, rhs, values) in submitted:
            require(key in rows, f"extra or duplicate row {key}")
            rel, value, entries = rows.pop(key)
            if (op, rhs) != (rel, value):
                detail = f"row {key}: MPS={rel} {value}, Lean={op} {rhs}"
                if op != rel:
                    constructor = {"G": ".ge", "L": ".le", "E": ".eq"}[rel]
                    detail += f". To preserve the MPS row, use {constructor} with the original coefficients."
                raise ValueError(detail)
            if entries != values:
                for col in sorted(entries.keys() | values.keys()):
                    if entries.get(col) != values.get(col):
                        raise ValueError(f"row {key}, column {col}: MPS={entries.get(col, 0)}, Lean={values.get(col, 0)}")
        if rows:
            raise ValueError(f"missing row {next(iter(rows))}")
        return {"columns": len(columns), "rows": count,
                "variable_map": [order[key] for key in actual]}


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
    require(sys.platform == "linux" and Path("/usr/bin/bwrap").is_file(),
            "model binding on Linux requires bubblewrap (/usr/bin/bwrap)")
    args = ["/usr/bin/bwrap", "--unshare-all", "--die-with-parent", "--proc", "/proc",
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
    binary = Path(os.environ.get("RIFT_EXPORT_BIN", TOOLS / "rift-export"))
    return binary.resolve(strict=True) if binary.is_file() else None


@contextmanager
def lean_job(prefix, roots, source, artifacts, args, *, writable=None, output=None,
             serve=False, waiting=False, threads=None):
    harness = TOOLS / "Export.lean"
    readable = [prefix, *roots, source, artifacts, harness]
    # The native executable is host-installed. It runs either a single
    # isolated compiler or the fixed exporter, never both in one process.
    native = native_exporter() if args[:2] == ["--run", str(harness)] else None
    if native:
        readable.append(native)
    cmd = sandbox(prefix, readable, writable, native)
    threads = str(threads or min(2, int(os.environ.get("LEAN_NUM_THREADS", "2"))))
    if native:
        cmd += [str(native), *args[2:]]
    else:
        cmd += [str(prefix / "bin/lean"), "-s", "131072", "-j", threads, *args]
    env = {"LEAN_PATH": os.pathsep.join(map(str, [*roots, artifacts])),
           "LEAN_SYSROOT": str(prefix),
           "PATH": str(prefix / "bin"), "LANG": "en_US.UTF-8", "LEAN_NUM_THREADS": threads}
    # Keep Lean's temporary files (including bv_decide certificates) inside the sandbox.
    if writable:
        env["TMPDIR"] = str(writable)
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
            try:
                yield finish
            finally:
                if result.poll() is None:
                    result.kill()


def run_lean(*args, **kwargs):
    with lean_job(*args, **kwargs) as finish:
        finish()


def rebuild(prefix, roots, source, lookup, built, files, module, threads, warm):
    compiled = {}
    visiting = set()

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
        for path in deps:
            if path.is_relative_to(lookup):
                visit(".".join(path.relative_to(lookup).with_suffix("").parts))
            else:
                require(any(path.is_relative_to(root) for root in roots),
                        f"unknown import {path}")
        # No workspace .olean, shared object, or stale compilation output is loaded.
        with ExitStack() as scope:
            obj = None
            if warm:
                finish, candidate = warm.pop(0)
                try:
                    finish([name, file, str(candidate)])
                    if candidate.is_file():
                        obj = candidate
                except (ValueError, BrokenPipeError):
                    # The normal frontend gives full diagnostics on failure.
                    pass
            if obj is None:
                tmp = Path(scope.enter_context(TemporaryDirectory(dir=Path.cwd())))
                obj = tmp / "Module.olean"
                run_lean(prefix, roots, source, built, ["-o", str(obj), file],
                         writable=tmp, threads=threads)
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
    receipt["exporter"] = "native" if native_exporter() else "interpreter"
    receipt["exact_original_hash"] = digest(original)
    prefix = Path(os.environ["RIFT_LEAN_PREFIX"]).resolve(strict=True)
    roots = [Path(p).resolve(strict=True) for p in os.environ["LEAN_PATH"].split(os.pathsep)
             if p and Path(p).is_absolute()]
    require(prefix / "lib/lean" in roots, "missing trusted Lean root")
    version = subprocess.check_output([prefix / "bin/lean", "--version"], timeout=15, text=True)
    receipt["lean_version"] = version.strip()
    expected = receipt["toolchain"].split(":v")[-1]
    require(version.startswith(f"Lean (version {expected},"), f"unexpected toolchain: {version}")
    mathlib = next(p.parents[3] for p in roots if (p / "Mathlib.olean").is_file())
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
    harness = ["--run", str(TOOLS / "Export.lean")]
    expanded = Path("expanded.jsonl")
    with ExitStack() as scope:
        out = scope.enter_context(expanded.open("xb"))
        export = None
        if budget > 1:
            export = scope.enter_context(lean_job(prefix, roots, source, built,
                [*harness, "--wait"], output=out, waiting=True, threads=1))
        warm = []

        def preload(flag):
            tmp = Path(scope.enter_context(TemporaryDirectory(dir=Path.cwd())))
            compiler = scope.enter_context(lean_job(prefix, roots, source, built,
                [*harness, flag], writable=tmp, waiting=True, threads=1))
            warm.append((compiler, tmp / "Module.olean"))

        if submission is None and receipt["exporter"] == "native":
            preload("--compile")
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
        # A single-module submission never needs a second Lean environment.
        if warm and len(files) > 1 and budget > 1:
            preload("--compile-after")
        compiled = rebuild(prefix, roots, source, lookup, built, files, module,
                           min(2, max(1, budget - 1)), warm)
        receipt["dependencies"] = compiled
        receipt["model_decl_identity"] = identity({k: receipt[k] for k in (
            "toolchain", "lean_version", "mathlib_revision", "library_manifest_hash",
            "declaration_name", "module", "dependencies")})
        args = [module, decl, *compiled]
        if export:
            export(args)
        else:
            run_lean(prefix, roots, source, built, [*harness, *args], output=out, threads=1)
    receipt["expanded_exact_hash"] = digest(expanded)
    matched = None
    if submission is None:
        print("COMPARE", flush=True)
        matched = json.loads(input())
    receipt.update(matched or compare(original, expanded))


if __name__ == "__main__":
    if sys.argv[1] in ("--solve", "--serve"):
        home = Path.cwd()
        roots = [Path(p).resolve(strict=True) for p in os.environ["LEAN_PATH"].split(os.pathsep)
                 if p and Path(p).is_absolute()]
        run_lean(Path(os.environ["RIFT_LEAN_PREFIX"]).resolve(strict=True), roots, home, home,
                 ["--run", str(TOOLS / "Export.lean"), *sys.argv[1:]], writable=home / "exports",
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
