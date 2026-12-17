"""Build a frozen Lean challenge, then compare the submitted proof in isolation."""
import argparse
import ctypes
import decimal
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from fractions import Fraction

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import facts as store

TARGET = "RiftProof.goal"
# Lake.CLI.Check.primitiveTargets and builtinTargets for the pinned toolchain.
ROOTS = """Nat.add Nat.sub Nat.mul Nat.pow Nat.gcd Nat.div Nat.mod Nat.beq Nat.ble
Nat.land Nat.lor Nat.xor Nat.shiftLeft Nat.shiftRight String.ofList Char.ofNat
List eagerReduce Nat String String.mk Char optParam autoParam semiOutParam outParam
Quot Quot.mk Quot.lift Quot.ind""".split()
MAX = 64 << 20


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def read(path, limit=MAX):
    with path.open("rb") as f:
        buf = f.read(limit + 1)
    require(len(buf) <= limit, "input too large")
    return buf


def load_model(path):
    with path.open("rb") as f:
        compressed = f.read(2) == b"\x1f\x8b"
    with (gzip.open if compressed else open)(path, "rb") as f:
        data = f.read((512 << 20) + 1)
    require(len(data) <= 512 << 20 and b"\0" not in data, "invalid MPS input")
    data.decode("utf8")
    return data


def expand(ref):
    require(isinstance(ref, dict), "invalid broker reference")
    if "fact_id" not in ref or "model" in ref:
        return ref
    require(set(ref) == {"fact_id"}, "expected a single fact ID")
    fid = ref["fact_id"]
    require(isinstance(fid, str) and len(fid) == 64 and
            all(c in "0123456789abcdef" for c in fid), "invalid fact ID")
    client = os.environ.get("RIFT_CP_BROKER") or os.environ.get("RIFT_HIGHS_BROKER")
    require(client, "pack the proof inside the active broker session")
    fact = json.loads(subprocess.check_output([client, "broker", "fact", fid]))
    store.validate(fact)
    require(fact["fact_id"] == fid, "wrong broker snapshot")
    return fact


def references(data):
    refs = json.loads(data)
    require(isinstance(refs, list) and len(refs) <= 64, "invalid facts list")
    return [expand(r) for r in refs]


def pack(folder):
    bundle = {"solution": read(folder / "Solution.lean").decode()}
    if (folder / "Native.lean").is_file():
        bundle["native"] = read(folder / "Native.lean").decode()
    if (folder / "facts.json").is_file():
        bundle["facts"] = references(read(folder / "facts.json"))
    return bundle


def generate(base, source, args, bundle):
    require(isinstance(bundle, dict) and set(bundle) <= {"solution", "native", "facts"},
            "expected a RIFT proof bundle")
    require(isinstance(bundle.get("solution"), str), "missing solution")
    facts = bundle.get("facts", [])
    require(isinstance(facts, list) and len(facts) <= 64, "invalid facts list")
    (base / "original.mps").write_bytes(source)
    imports = ["import RiftModel"]
    defs = ['def original : String := include_str "original.mps"']
    premises = []
    if "native" in bundle:
        require(args.mode in ("native", "solver"), "native path disabled")
        (base / "Native.lean").write_text(bundle["native"])
        (base / "Computations.lean").write_text(
            "import NativeGate\nnamespace Computations\nrift_native_definitions\nend Computations\n")
        imports.append("import Computations")
        premises.append("Computations.check original = true")
    for i, fact in enumerate(facts):
        allowed = os.getenv("RIFT_BROKER_ALLOWED", "cp-sat,highs").split(",")
        require(args.mode == "solver" and isinstance(fact, dict)
                and fact.get("backend") in allowed and fact["backend"] in store.VERSIONS,
                "unsupported or disabled broker fact")
        if "fact_id" in fact:
            definition, premise = store.premise(i, fact)
            if fact["backend"] == "cp-sat" and "import RiftCP" not in imports:
                imports.append("import RiftCP")
            defs.append(definition)
            premises.append(premise)
            continue
        require(set(fact) == {"backend", "mps"}, "unexpected solver fields")
        text = source if fact["mps"] == "@original" else fact["mps"].encode()
        require(b"\0" not in text, "invalid auxiliary model")
        (base / f"fact{i}.mps").write_bytes(text)
        defs.append(f'def aux{i} : String := include_str "fact{i}.mps"')
        premises.append(f"Rift.onInput aux{i} Rift.MPS.infeasible")
    kind = args.kind
    if kind in ("bound", "optimal"):
        require(args.value and len(args.value) <= 1024 and
                all(c in "0123456789.+-eE" for c in args.value), "expected a decimal goal")
        d = decimal.Decimal(args.value)
        require(d.is_finite() and abs(d.as_tuple().exponent) <= 2048, "invalid goal")
        q = Fraction(d)
        value = f"({q.numerator} : Rat)"
        if q.denominator != 1:
            value = f"({value} / {q.denominator})"
        goal = f"m.{kind} {value}"
    else:
        require(args.value is None, "unexpected numeric goal")
        goal = f"m.{kind}"
    sense = "true" if args.sense == "max" else "false"
    premises.append(f"Rift.onInput original (fun m => m.maximize = {sense} ∧ {goal})")
    contract = "def Contract : Prop :=\n  " + " →\n  ".join(premises)
    (base / "Generated.lean").write_text("\n".join(imports + defs + [contract]) + "\n")
    gate = ""
    if "native" in bundle:
        conclusion = " → ".join(premises[1:])
        gate = (f"theorem RiftProof.discharge (p : Contract) : {conclusion} :=\n"
                "  p (by native_decide)\n")
    (base / "Challenge.lean").write_text("import Generated\n" + gate +
                                        f"theorem {TARGET} : Contract := by sorry\n")
    return facts


def net_filter(fd):
    # Use a separate PID namespace and block network creation, including io_uring.
    lib = ctypes.CDLL("libseccomp.so.2")
    lib.seccomp_init.restype = ctypes.c_void_p
    ctx = ctypes.c_void_p(lib.seccomp_init(0x7FFF0000))  # SCMP_ACT_ALLOW
    require(ctx.value, "seccomp unavailable")
    try:
        for name in [b"socket", b"connect", b"io_uring_setup", b"ptrace"]:
            nr = lib.seccomp_syscall_resolve_name(name)
            require(nr >= 0 and lib.seccomp_rule_add(ctx, 0x50001, nr, 0) == 0,
                    "cannot install verification filter")
        require(lib.seccomp_export_bpf(ctx, fd.fileno()) == 0, "bad seccomp filter")
        fd.seek(0)
    finally:
        lib.seccomp_release(ctx)


class Replay:
    def __init__(self, root):
        self.root = root
        self.base, self.work, self.out = (root / d for d in ("base", "work", "out"))
        for d in [self.base, self.work, self.out]:
            d.mkdir()
        self.prefix = Path(os.environ["RIFT_LEAN_PREFIX"]).resolve(strict=True)
        deps = [Path(p).resolve() for p in os.environ["RIFT_MATHLIB"].split(":")
                if p and Path(p).is_dir()]
        require(deps, "RIFT_MATHLIB contains no Lean libraries")
        version = subprocess.check_output([self.prefix / "bin/lean", "--version"], text=True)
        require(version.startswith("Lean (version 4.36.0,"), "expected Lean 4.36.0")
        self.mounts = [self.prefix, *deps]
        self.env = {"PATH": str(self.prefix / "bin") + ":/usr/bin:/bin", "HOME": "/tmp",
                    "LEAN_SYSROOT": str(self.prefix),
                    "LEAN_PATH": ":".join(map(str, [self.base, *deps])), "LANG": "C.UTF-8"}

    def run(self, cmd, cwd, readonly=(), write=False, output=None):
        env = self.env.copy()
        mounts = list(dict.fromkeys([*self.mounts, *readonly, cwd]))
        if cwd == self.work:
            env["LEAN_PATH"] += ":" + str(self.work)
        with tempfile.TemporaryFile() as filt, tempfile.TemporaryFile() as log:
            if sys.platform == "linux":
                net_filter(filt)
                outer = ["/usr/bin/bwrap", "--die-with-parent", "--unshare-user",
                         "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--new-session",
                         "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]
                for p in [Path("/usr"), Path("/bin"), Path("/lib"), Path("/lib64"), Path("/etc/alternatives/which"), *mounts]:
                    if p.exists():
                        outer += ["--bind" if write and p == cwd else "--ro-bind", p, p]
                outer += ["--chdir", cwd, "--seccomp", "0", "--"]
            elif sys.platform == "darwin":
                scratch = Path(tempfile.mkdtemp(dir=self.root)).resolve()
                env.update(HOME=str(scratch), TMPDIR=str(scratch))
                mounts = [p.resolve() for p in mounts] + [scratch]
                allowed = " ".join(f"(subpath {json.dumps(str(p))})" for p in mounts)
                policy = ('(version 1)(deny default)(allow process-exec process-fork '
                          'sysctl-read)(allow signal (target same-sandbox))(allow file-read-metadata)'
                          '(allow file-read* (literal "/")(subpath "/private/var/db/dyld")'
                          '(subpath "/usr/bin")(subpath "/usr/lib")(subpath "/usr/share")'
                          '(subpath "/usr/libexec")(subpath "/Library/Developer/CommandLineTools") '
                          '(subpath "/System")(subpath "/dev")(subpath "/private/etc") '
                          '(subpath "/bin") ' + allowed + ')')
                policy += f'(allow file-write* (literal "/dev/null")(subpath {json.dumps(str(scratch))}))'
                if write:
                    policy += f'(allow file-write* (subpath {json.dumps(str(cwd.resolve()))}))'
                outer = ["/usr/bin/sandbox-exec", "-p", policy]
            else:
                raise ValueError("no independent proof sandbox for this platform")
            status = subprocess.run([*outer, *cmd], env=env, cwd=cwd, stdin=filt,
                                    stdout=output or log, stderr=log, timeout=600)
            if status.returncode:
                log.seek(max(0, log.tell() - 3000))
                raise ValueError(f"{cmd[0]} failed ({status.returncode}): " + log.read().decode(errors="replace"))

    def build(self, bundle, draft=False):
        modules = ["RiftMPS", "RiftModel"]
        if any(f.get("backend") == "cp-sat" and "fact_id" in f for f in bundle.get("facts", [])):
            modules.append("RiftCP")
        if "native" in bundle:
            modules.extend(["NativeGate", "Computations"])
        modules.append("Generated")
        if not draft:
            modules.append("Challenge")
        for m in modules:
            path = self.base / f"{m}.lean"
            if not path.exists():
                shutil.copyfile(HERE / path.name, path)
            cmd = ["lean", "-j2", "-o", m + ".olean", path]
            if draft:
                subprocess.run(cmd, cwd=self.base, env=self.env, check=True)
            else:
                self.run(cmd, self.base, write=True)

    def broker(self, facts):
        if not facts:
            return []
        root = os.getenv("RIFT_FACT_CACHE")
        cache = Path(root) if root else None
        known, receipts = {}, []
        for i, fact in enumerate(facts):
            backend = fact["backend"]
            snapshot = "fact_id" in fact
            key = store.digest(fact)
            if key in known:
                receipts.append({**known[key], "cache_hit": True})
                continue
            actual = store.lookup(cache, fact) if cache and snapshot else None
            hit = actual is not None
            if not hit:
                python = Path(os.environ["RIFT_SOLVER_PYTHON"])
                require(python.is_absolute(), "expected a trusted absolute solver interpreter")
                site = os.getenv("RIFT_SOLVER_SITE", "")
                cmd = [python, "-I", "-B"]
                if site:
                    cmd.append("-S")
                cmd.extend([HERE / "broker.py", "replay" if snapshot else "mps", site, backend])
                with tempfile.TemporaryFile() as export:
                    if snapshot:
                        export.write(store.encode(fact))
                    else:
                        path = self.base / f"fact{i}.mps"
                        shutil.copyfile(HERE / "Export.lean", self.base / "Export.lean")
                        self.run(["lean", "--run", "Export.lean", path], self.base, output=export)
                    export.seek(0)
                    env = {"PATH": "/usr/bin:/bin"}
                    if cache:
                        env["RIFT_FACT_CACHE"] = str(cache)
                    run = subprocess.run(cmd, cwd=self.root, env=env,
                                         stdin=export, capture_output=True, timeout=600)
                    require(run.returncode == 0, run.stderr[-1500:].decode(errors="replace"))
                    actual, hit = json.loads(run.stdout)
                    store.validate(actual)
                    if cache and not hit:
                        store.publish(cache, actual)
            known[key] = store.receipt(actual, hit)
            receipts.append(known[key])
        return receipts

    def compare(self, solution):
        (self.work / "Solution.lean").write_text(solution)
        self.run(["lean", "-j2", "-s", "65536", "-o", "Solution.olean",
                  self.work / "Solution.lean"], self.work, [self.base], write=True)
        for mod, folder in [("Challenge", self.base), ("Solution", self.work)]:
            with (self.out / mod).open("wb") as f:
                self.run(["leanexport", mod, "--", TARGET, *ROOTS], folder, [self.base], output=f)
        shutil.copyfile(HERE / "comparator.json", self.out / "comparator.json")
        # Outer sandbox already encloses the comparator and its kernel subprocess.
        # Never mount the candidate's working directory for this step.
        self.run(["lake", "comparator", "--inadvisably-no-sandbox",
                  "--config", self.out / "comparator.json",
                  "--challenge-from-export", self.out / "Challenge",
                  "--solution-from-export", self.out / "Solution"], self.out)


def main():
    p = argparse.ArgumentParser(prog="rift proof")
    p.add_argument("action", choices=["pack", "prepare", "verify"])
    p.add_argument("proof", type=Path, help="source folder or packed JSON")
    p.add_argument("--model", type=Path, default=os.getenv("RIFT_MPS"))
    p.add_argument("--kind", choices=["bound", "optimal", "infeasible", "unbounded"])
    p.add_argument("--value")
    p.add_argument("--sense", choices=["min", "max"], default="min")
    p.add_argument("--mode", choices=["kernel", "native", "solver"], default=os.getenv("RIFT_PROOF_MODE", "solver"))
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    if args.action == "pack":
        packed = store.encode(pack(args.proof))
        require(len(packed) <= MAX, "packed proof exceeds 64 MiB")
        print(packed.decode())
        return
    require(args.kind and args.model, "supply --kind and --model")
    source = load_model(args.model)
    if args.action == "prepare":
        require(args.out and not args.out.exists(), "choose a new --out directory")
        args.out.mkdir()
        job = Replay(args.out.resolve())
        bundle = {"solution": ""}
        for name, key in [("Native.lean", "native"), ("facts.json", "facts")]:
            if (args.proof / name).exists():
                data = read(args.proof / name).decode()
                bundle[key] = data if key == "native" else references(data)
        generate(job.base, source, args, bundle)
        job.build(bundle, draft=True)
        print(job.base / "Generated.lean")
        return
    bundle = pack(args.proof) if args.proof.is_dir() else json.loads(read(args.proof))
    with tempfile.TemporaryDirectory() as tmp:
        job = Replay(Path(tmp).resolve())
        facts = generate(job.base, source, args, bundle)
        job.build(bundle)
        receipts = job.broker(facts)
        job.compare(bundle["solution"])
        level = "solver" if facts else ("native" if "native" in bundle else "kernel")
        print(json.dumps({"path": level, "sha256": hashlib.sha256(source).hexdigest(),
                          "kind": args.kind, "sense": args.sense, "value": args.value,
                          "facts": receipts}, separators=(",", ":")))


if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        sys.exit(f"RIFT proof rejected: {e}")
