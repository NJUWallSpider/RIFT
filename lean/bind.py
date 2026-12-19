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
from fractions import Fraction
from functools import lru_cache
from pathlib import Path
from tempfile import TemporaryDirectory

TOOLS = Path(__file__).resolve().parent
IDENT = re.compile(r"[^\W\d][\w']*(?:\.[^\W\d][\w']*)*")
RATIONAL = re.compile(r"-?[0-9]+(?:/[1-9][0-9]*)?")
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
    require(type(text) is str and RATIONAL.fullmatch(text), f"expected exact fraction, got {text!r}")
    return Fraction(text)


def bound(text):
    return None if text is None else rational(text)


def valid_name(name):
    return type(name) is str and name and all(ord(c) >= 32 and ord(c) != 127 for c in name)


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
        require(type(i) is int and 0 <= i < len(names), f"invalid column index {i}")
        key = names[i]
        require(key not in result, f"duplicate term for column {key}")
        result[key] = rational(q)
        require(result[key], f"zero term for column {key}")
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
            require(actual[key] == value, f"column {key} domain: MPS={value}, Lean={actual[key]}")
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


def sandbox(prefix, readable, writable):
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
    for key, value in [(resource.RLIMIT_CPU, 300), (resource.RLIMIT_FSIZE, 2 << 30),
                       (resource.RLIMIT_CORE, 0)]:
        _, hard = resource.getrlimit(key)
        cap = value if hard == resource.RLIM_INFINITY else min(hard, value)
        resource.setrlimit(key, (cap, cap))
    if sys.platform == "linux":
        resource.setrlimit(resource.RLIMIT_AS, (32 << 30, 32 << 30))


def run_lean(prefix, roots, source, artifacts, args, *, writable=None, output=None):
    harness = TOOLS / "Export.lean"
    readable = [prefix, *roots, source, artifacts, harness]
    cmd = sandbox(prefix, readable, writable)
    threads = str(min(2, int(os.environ.get("LEAN_NUM_THREADS", "2"))))
    cmd += [str(prefix / "bin/lean"), "-s", "131072", "-M", "4096", "-j", threads, *args]
    env = {"LEAN_PATH": os.pathsep.join(map(str, [*roots, artifacts])),
           "PATH": str(prefix / "bin"), "LANG": "en_US.UTF-8", "LEAN_NUM_THREADS": threads}
    # Keep Lean's temporary files (including bv_decide certificates) inside the sandbox.
    if writable:
        env["TMPDIR"] = str(writable)
    with (Path.cwd() / "compile.log").open("ab") as log:
        start = log.tell()
        result = subprocess.run(cmd, cwd=source, env=env, preexec_fn=limit,
                                stdin=subprocess.DEVNULL, stdout=output or log, stderr=log,
                                timeout=360, check=False)
    if result.returncode:
        with Path("compile.log").open("rb") as log:
            log.seek(0, os.SEEK_END)
            log.seek(max(start, log.tell() - 2400))
            detail = log.read().decode(errors="replace")
        raise ValueError(f"Lean exited {result.returncode}. {detail}")


def rebuild(prefix, roots, source, lookup, built, files, module):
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
            run_lean(prefix, roots, source, lookup, ["--deps", file], output=out)
            out.seek(0)
            deps = [Path(row.rstrip("\n")) for row in out]
        for path in deps:
            if path.is_relative_to(lookup):
                visit(".".join(path.relative_to(lookup).with_suffix("").parts))
            else:
                require(any(path.is_relative_to(root) for root in roots),
                        f"unknown import {path}")
        # No workspace .olean, shared object, or stale compilation output is loaded.
        with TemporaryDirectory(dir=Path.cwd()) as tmp:
            obj = Path(tmp) / "Module.olean"
            run_lean(prefix, roots, source, built, ["-o", str(obj), file], writable=Path(tmp))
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


def bind(archive, module, decl, original, receipt):
    receipt.update(model_snapshot_hash=digest(archive), exact_original_hash=digest(original))
    module_path(module)
    module_path(decl)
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
    files = unpack(archive, source, lookup, roots)
    compiled = rebuild(prefix, roots, source, lookup, built, files, module)
    receipt["dependencies"] = compiled
    receipt["model_decl_identity"] = identity({k: receipt[k] for k in (
        "toolchain", "lean_version", "mathlib_revision", "library_manifest_hash",
        "declaration_name", "module", "dependencies")})
    expanded = Path("expanded.jsonl")
    with expanded.open("xb") as out:
        run_lean(prefix, roots, source, built,
                 ["--run", str(TOOLS / "Export.lean"), module, decl, *compiled], output=out)
    receipt["expanded_exact_hash"] = digest(expanded)
    receipt.update(compare(original, expanded))


if __name__ == "__main__":
    if sys.argv[1] == "--solve":
        home = Path.cwd()
        roots = [Path(p).resolve(strict=True) for p in os.environ["LEAN_PATH"].split(os.pathsep)
                 if p and Path(p).is_absolute()]
        run_lean(Path(os.environ["RIFT_LEAN_PREFIX"]).resolve(strict=True), roots, home, home,
                 ["--run", str(TOOLS / "Export.lean"), *sys.argv[1:]], writable=home / "exports")
        sys.exit(0)
    archive, module, declaration, reference = sys.argv[1:]
    receipt = {"version": 1, "session_id": os.environ["RIFT_SESSION_ID"],
               "original_mps_hash": os.environ["RIFT_MODEL_ID"],
               "revision": int(os.environ["RIFT_BINDING_REVISION"]),
               "snapshot": os.environ.get("RIFT_SOURCE_SNAPSHOT"),
               "toolchain": os.environ["RIFT_TOOLCHAIN"],
               "mathlib_revision": os.environ["RIFT_MATHLIB_REVISION"],
               "library_manifest_hash": os.environ["RIFT_LIBRARY_HASH"],
               "validation_method": "exact-rational-v1",
               "module": module, "declaration_name": declaration}
    try:
        bind(Path(archive), module, declaration, Path(reference), receipt)
        receipt["verdict"] = "passed"
        print(f"PASS: {receipt['columns']} columns, {receipt['rows']} rows")
    except Exception as error:
        receipt.update(verdict="failed", detail=str(error)[:3000])
        print("FAIL:", receipt["detail"])
        sys.exit(1)
    finally:
        Path("receipt.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n")
