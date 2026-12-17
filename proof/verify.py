"""Build a frozen Lean challenge, then compare the submitted proof in isolation."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import fcntl
import time
import ctypes
import decimal
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from fractions import Fraction

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import facts as store

def names(bundle):
    # Old exported bundles remain independently replayable.
    if "import Generated" in bundle["solution"]:
        return "Generated", "Contract", "RiftProof.goal"
    return "Goal", "Goal", "solution"


# Lake.CLI.Check.primitiveTargets and builtinTargets for the pinned toolchain.
ROOTS = """Nat.add Nat.sub Nat.mul Nat.pow Nat.gcd Nat.div Nat.mod Nat.beq Nat.ble
Nat.land Nat.lor Nat.xor Nat.shiftLeft Nat.shiftRight String.ofList Char.ofNat
List eagerReduce Nat String String.mk Char optParam autoParam semiOutParam outParam
Quot Quot.mk Quot.lift Quot.ind""".split()
MAX = 64 << 20
MODULE_PARTS = (".olean", ".olean.server", ".olean.private", ".ir", ".ir.sig")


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


def expand(fid):
    client = os.environ.get("RIFT_CP_BROKER") or os.environ.get("RIFT_HIGHS_BROKER")
    require(client, "rift_fact needs the active broker session or a frozen proof bundle")
    try:
        fact = json.loads(subprocess.check_output([client, "broker", "fact", fid]))
    except subprocess.CalledProcessError as error:
        raise ValueError(f"rift_fact {fid} is unavailable in this session") from error
    store.validate(fact)
    require(fact["fact_id"] == fid, "wrong broker snapshot")
    return fact


def pack(folder, *, draft=False):
    source = read(folder / "Solution.lean").decode()
    bundle = {"solution": "" if draft else source}
    if (folder / "Native.lean").is_file():
        bundle["native"] = read(folder / "Native.lean").decode()
    ids = store.fact_ids(source)
    if ids:
        bundle["facts"] = [expand(fid) for fid in ids]
    return bundle


def parallel_ok():
    if sys.platform == "linux":
        try:
            available = next(line for line in Path("/proc/meminfo").read_text().splitlines()
                             if line.startswith("MemAvailable:"))
            if int(available.split()[1]) < 4 * 1024 * 1024:
                return False
            limit = Path("/sys/fs/cgroup/memory.max")
            if limit.is_file() and (n := limit.read_text().strip()).isdigit() and int(n) < 4 << 30:
                return False
        except (OSError, StopIteration, ValueError):
            return False
    return (os.cpu_count() or 1) >= 2


def ms(start):
    return round((time.monotonic() - start) * 1000)


def prelude():
    return bool(os.getenv("RIFT_LEAN_LIB")) or any(
        (Path(p) / "Mathlib/Tactic/Ring.olean").is_file()
        for p in os.getenv("RIFT_MATHLIB", "").split(os.pathsep) if p)


def generate(base, source, args, bundle):
    require(isinstance(bundle, dict) and set(bundle) <= {"solution", "native", "facts"},
            "expected a RIFT proof bundle")
    require(isinstance(bundle.get("solution"), str), "missing solution")
    facts = bundle.get("facts", [])
    require(isinstance(facts, list) and len(facts) <= 64, "invalid facts list")
    ids = store.fact_ids(bundle["solution"])
    # Older offline packages carried snapshots without inline declarations.
    if ids or (os.getenv("RIFT_PROOF_CACHE") and bundle["solution"]):
        require(ids == [f.get("fact_id") if isinstance(f, dict) else None for f in facts],
                "rift_fact declarations do not match the frozen facts")
    (base / "original.mps").write_bytes(source)
    imports = ["import Instance"]
    defs = []
    premises = []
    if "native" in bundle:
        require(args.mode in ("native", "solver"), "native path disabled")
        require(isinstance(bundle["native"], str), "expected Native.lean source")
        (base / "Native.lean").write_text(bundle["native"])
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
    if facts and all("fact_id" in fact for fact in facts):
        # The host builds the premises. This command only checks citations in Lean.
        available = json.dumps([fact["fact_id"] for fact in facts])
        defs.append(f'''elab "rift_fact " id:str : command => do
  unless {available}.contains id.getString do
    throwErrorAt id "Unknown rift_fact. Put each citation directly after the imports."''')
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
    if "native" in bundle:
        # Elaborate the frozen claim and solver facts without any agent declarations.
        claim = "abbrev RiftClaim : Prop :=\n  " + " →\n  ".join(premises)
        (base / "RiftClaim.lean").write_text("\n".join(imports + defs + [claim]) + "\n")
        imports, defs = ["import RiftClaim", "import Computations"], []
        premises = ["Computations.check original = true", "RiftClaim"]
    module, prop, theorem = names(bundle)
    contract = f"def {prop} : Prop :=\n  " + " →\n  ".join(premises)
    (base / f"{module}.lean").write_text("\n".join(imports + defs + [contract]) + "\n")
    (base / "Challenge.lean").write_text(
        f"import {module}\ntheorem {theorem} : {prop} := by sorry\n")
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
        self.mathlib = next((p for p in deps if (p / "Mathlib").is_dir()), None)
        version = subprocess.check_output([self.prefix / "bin/lean", "--version"], text=True)
        require(version.startswith("Lean (version 4.36.0,"), "expected Lean 4.36.0")
        self.lib = Path(os.environ["RIFT_LEAN_LIB"]).resolve() if os.getenv("RIFT_LEAN_LIB") else None
        self.native_bin = self.lib.parent / "native" if self.lib else None
        if self.lib:
            deps.insert(0, self.lib)
        self.mounts = [self.prefix, *deps]
        self.cache = Path(os.environ.get("RIFT_PROOF_CACHE", self.root / "cache"))
        self.jobs = max(1, min(2, int(os.getenv("RIFT_PROOF_THREADS", "2"))))
        self.stats = {}
        self.native_binding = None
        binaries = [self.prefix / "bin/lean"]
        if self.native_bin:
            binaries.extend([self.prefix / "bin/leanc", self.native_bin / "libRift.a"])
        self.environment = store.digest([version, list(map(str, self.mounts)), sys.platform,
            [(p.stat().st_size, p.stat().st_mtime_ns) for p in binaries],
            *[hashlib.sha256((HERE / f).read_bytes()).hexdigest() for f in
              ("NativeGate.lean", "RiftMPS.lean", "verify.py")]])

        self.env = {"PATH": str(self.prefix / "bin") + ":/usr/bin:/bin", "HOME": "/tmp",
                    "LEAN_SYSROOT": str(self.prefix),
                    "LEAN_PATH": ":".join(map(str, [self.base, *deps])), "LANG": "C.UTF-8"}

    def run(self, cmd, cwd, readonly=(), write=False, output=None, expected=0):
        env = self.env.copy()
        mounts = list(dict.fromkeys([*self.mounts, *readonly, cwd]))
        if cwd == self.work:
            env["LEAN_PATH"] += ":" + str(self.work)
        with tempfile.TemporaryFile() as filt, tempfile.TemporaryFile() as log:
            if sys.platform == "linux":
                net_filter(filt)
                outer = [shutil.which("bwrap") or "/usr/bin/bwrap", "--die-with-parent", "--unshare-user",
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
            log.seek(max(0, log.tell() - 3000))
            messages = log.read().decode(errors="replace")
            if status.returncode != expected:
                raise ValueError(f"{cmd[0]} failed ({status.returncode}): " + messages)
            return messages

    @contextmanager
    def stage(self, key):
        """One producer per immutable cache entry, including across processes."""
        entry = self.cache / key
        entry.parent.mkdir(parents=True, exist_ok=True)
        with (entry.parent / (entry.name + ".lock")).open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            if entry.is_dir():
                yield entry, True
                return
            with tempfile.TemporaryDirectory(dir=self.cache) as temp:
                staging = Path(temp)
                yield staging, False
                staging.rename(entry)

    def modules(self, key, names):
        with self.stage(key) as (folder, hit):
            for name in names:
                source = self.base / (name + ".lean")
                if not source.exists():
                    shutil.copyfile(HERE / source.name, source)
                parts = MODULE_PARTS if name in ("RiftMPS", "NativeGate") else (".olean",)
                outputs = [name + part for part in parts]
                cmd = ["lean", "-j" + str(self.jobs), "-o", outputs[0]]
                if not hit:
                    cmd.append(source)
                    self.run(cmd, self.base, write=True)
                for f in outputs:
                    if hit:
                        shutil.copyfile(folder / f, self.base / f)
                    else:
                        shutil.copyfile(self.base / f, folder / f)
        return hit

    def input(self, source=None):
        original = self.base / "original.mps"
        if source is not None:
            original.write_bytes(source)
        else:
            source = original.read_bytes()
        self.model = hashlib.sha256(source).hexdigest()
        common = ["RiftMPS", "NativeGate", "RiftCP", "RiftModel"]
        if prelude():
            common.append("RiftPrelude")
        if self.lib:
            for name in common:
                shutil.copyfile(HERE / (name + ".lean"), self.base / (name + ".lean"))
        else:
            self.modules("common/" + self.environment, common)
        pre = "RiftPrelude" if prelude() else "RiftModel"
        (self.base / "Instance.lean").write_text(
            f'import {pre}\ndef original : String := include_str "original.mps"\n')
        self.stats["input_hit"] = self.modules("input/" + store.digest([self.model, self.environment]), ["Instance"])

    def publish(self, folder):
        for f in self.base.iterdir():
            if f.name.endswith((".lean", ".mps", *MODULE_PARTS)) and f.name != "Challenge.lean":
                shutil.copyfile(f, folder / f.name)

    def computation_source(self, source):
        # Read the actual Lean header, never splice user text into the trusted module.
        # Keep the parser transparent to local proofs without re-exporting its private helpers.
        imports = ["module", "public import RiftMPS", "import all RiftMPS", "meta import NativeGate"]
        if "lemma" in source and self.mathlib and (self.mathlib / "Mathlib/Tactic/Lemma.olean").is_file():
            imports.append("public meta import Mathlib.Tactic.Lemma")
        if "Mathlib" in source:
            with tempfile.TemporaryFile() as out:
                self.run(["lean", "--deps-json", "Native.lean"], self.base, output=out)
                out.seek(0)
                header = json.load(out)["imports"][0]
            require(not header["errors"], "invalid Native.lean header")
            for entry in header["result"]["imports"]:
                name = entry["module"]
                if name.split(".")[0] != "Mathlib":
                    continue  # NativeGate checks every other import against preloaded modules.
                require(self.mathlib and re.fullmatch(r"Mathlib(?:\.[\w']+)*", name)
                        and (self.mathlib / (name.replace(".", "/") + ".olean")).is_file(),
                        f"unavailable native proof import: {name}")
                imports.append("public meta import " + name)
        return "\n".join(dict.fromkeys(imports)) + (
            "\npublic section\nnamespace Computations\nrift_native_definitions\nend Computations\n")

    def computations(self, source):
        if self.lib:
            for name in ("NativeGate", "RiftMPS"):
                path = self.lib / (name + ".lean")
                require(path.is_file() and path.read_bytes() == (HERE / path.name).read_bytes(),
                        f"stale {name} in RIFT_LEAN_LIB; rebuild the Lean profile with rift setup")
        wrapper = self.computation_source(source)
        (self.base / "Computations.lean").write_text(wrapper)
        binding = dict(model_sha256=self.model, source_sha256=hashlib.sha256(source.encode()).hexdigest(),
                       environment=self.environment, engine="leanc-O3" if self.native_bin else "native_decide")
        key = store.digest([binding, wrapper])
        files = ["Computations" + part for part in MODULE_PARTS]
        cmd = ["lean", "-j" + str(self.jobs), "-o", files[0]]
        if self.native_bin:
            files.append("Computations.c")
            cmd.extend(["-c", files[-1]])
        with self.stage("native/" + key + "/modules") as (folder, hit):
            if not hit:
                # No writes to the host inputs, challenge, or downstream proof environment.
                with tempfile.TemporaryDirectory(dir=self.root) as tmp:
                    build = Path(tmp)
                    (build / "Native.lean").write_text(source)
                    (build / "Computations.lean").write_text(wrapper)
                    messages = self.run([*cmd, "Computations.lean"], build, [self.base], write=True)
                    (folder / "diagnostics").write_text(messages)
                    for name in files:
                        require((build / name).is_file() and not (build / name).is_symlink(), "invalid native output")
                        shutil.copyfile(build / name, folder / name)
            for name in files:
                shutil.copyfile(folder / name, self.base / name)
            digest = store.digest({n: hashlib.sha256((self.base / n).read_bytes()).hexdigest() for n in files})
            manifest = folder / "sha256"
            if not hit:
                manifest.write_text(digest)
            require(digest == manifest.read_text(), "cached native artifacts changed")
            self.native_diagnostics = (folder / "diagnostics").read_text()
        binding["artifacts_sha256"] = digest
        self.native_binding = dict(binding, id=store.digest(binding))
        self.stats["definitions_hit"] = hit

    def build(self, bundle, native_only=False):
        start = time.monotonic()
        if native_only and self.native_bin:
            # The compiled entry point reads the frozen bytes directly, without Instance.
            self.model = hashlib.sha256((self.base / "original.mps").read_bytes()).hexdigest()
        else:
            self.input()
        claim = None
        if "native" in bundle:
            self.computations(bundle["native"])
            if not native_only:
                claim = store.digest([self.model, self.environment, bundle.get("facts", []),
                                      (self.base / "RiftClaim.lean").read_text()])
                self.stats["claim_hit"] = self.modules("claims/" + claim, ["RiftClaim"])
        if native_only:
            return
        module, _, self.theorem = names(bundle)
        self.target = store.digest([self.model, self.environment, claim, self.native_binding,
                                    bundle.get("facts", []), (self.base / f"{module}.lean").read_text()])
        with self.stage("targets/" + self.target) as (folder, hit):
            if hit:
                shutil.copyfile(folder / f"{module}.olean", self.base / f"{module}.olean")
            else:
                self.run(["lean", "-j1", "-o", f"{module}.olean", self.base / f"{module}.lean"], self.base, write=True)
                self.publish(folder)
        self.stats.update(target_hit=hit, target_id=self.target, prepare_ms=ms(start))

    def challenge(self):
        start = time.monotonic()
        with self.stage("challenges/" + self.target) as (folder, hit):
            if not hit:
                self.run(["lean", "-j1", "-o", "Challenge.olean", "Challenge.lean"], self.base, write=True)
                with (folder / "export").open("wb") as f:
                    self.run(["leanexport", "Challenge", "--", self.theorem, *ROOTS], self.base, output=f)
            shutil.copyfile(folder / "export", self.out / "Challenge")
        self.stats.update(challenge_hit=hit, challenge_ms=ms(start))

    def native(self):
        start = time.monotonic()
        binding = self.native_binding
        with self.stage("native/" + binding["id"] + "/result") as (folder, hit):
            receipt = folder / "receipt.json"
            if not hit:
                # No Solution module or agent-built artifact is visible in this tree.
                work = self.root / "decision"
                work.mkdir()
                if self.native_bin:
                    (work / "Decision.lean").write_text(
                        'module\nimport Computations\n'
                        'public def main : IO UInt32 := do\n'
                        '  let text ← IO.FS.readFile "original.mps"\n'
                        '  return if Computations.check text then 42 else 43\n')
                    self.run(["lean", "-j1", "-c", "Decision.c", "Decision.lean"], work, [self.base], True)
                    # Drop the unused meta initializer, never link proof libraries into the checker.
                    strip = "-Wl,-dead_strip" if sys.platform == "darwin" else "-Wl,--gc-sections"
                    self.run(["leanc", "-O3", "-ffunction-sections", "-fdata-sections", strip,
                              "-o", "decision", "Decision.c", self.base / "Computations.c",
                              self.native_bin / "libRift.a"], work, [self.base, self.native_bin], True)
                    compiled = ms(start)
                    shutil.copyfile(self.base / "original.mps", work / "original.mps")
                    self.run([work / "decision"], work, expected=42)
                else:
                    (work / "Decision.lean").write_text(
                        "import Computations\nimport Instance\n"
                        "example : Computations.check original = true := by native_decide\n")
                    compiled = 0
                    self.run(["lean", "-j1", "Decision.lean"], work, [self.base])
                result = dict(binding, verified=True, compile_ms=compiled, execute_ms=ms(start)-compiled)
                receipt.write_bytes(store.encode(result))
            result = json.loads(receipt.read_bytes())
            require(result.get("verified") is True and all(result.get(k) == v for k, v in binding.items()),
                    "native receipt does not match the compiled check")
        if hit:
            result.update(compile_ms=0, execute_ms=0)
        return dict(**result, cache_hit=hit, elapsed_ms=ms(start))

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
                        if self.native_bin:
                            self.run([self.native_bin / "Export", path], self.base, [self.native_bin], output=export)
                        else:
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
        self.challenge()
        start = time.monotonic()
        (self.work / "Solution.lean").write_text(solution)
        self.run(["lean", "-j" + str(self.jobs), "-s", "65536", "-o", "Solution.olean",
                  self.work / "Solution.lean"], self.work, [self.base], write=True)
        with (self.out / "Solution").open("wb") as f:
            self.run(["leanexport", "Solution", "--", self.theorem, *ROOTS], self.work, [self.base], output=f)
        self.stats["solution_ms"] = ms(start)
        start = time.monotonic()
        config = json.loads((HERE / "comparator.json").read_bytes())
        config["theorem_names"] = [self.theorem]
        (self.out / "comparator.json").write_bytes(store.encode(config))
        # Outer sandbox already encloses the comparator and its kernel subprocess.
        # Never mount the candidate's working directory for this step.
        self.run(["lake", "comparator", "--inadvisably-no-sandbox",
                  "--config", self.out / "comparator.json",
                  "--challenge-from-export", self.out / "Challenge",
                  "--solution-from-export", self.out / "Solution"], self.out)
        self.stats["kernel_ms"] = ms(start)


def online(args, client):
    def request(action, bundle=None, **fields):
        with tempfile.NamedTemporaryFile() as f:
            data = store.encode(bundle) if bundle is not None else b""
            require(len(data) <= MAX, "packed proof exceeds 64 MiB")
            f.write(data)
            f.flush()
            header = dict(action=action, **fields)
            if data:
                header["bytes"] = len(data)
            cmd = [client, "proof-ipc", json.dumps(header)]
            if data:
                cmd.append(f.name)
            result = json.loads(subprocess.check_output(cmd))
            require("error" not in result, result.get("error"))
            return result

    folder = args.proof
    marker = folder / ".rift/goal.json"
    if args.action == "status":
        result = request("status", id=str(folder))
    elif args.action == "native":
        result = request("native", {"native": read(folder / "Native.lean").decode()})
    else:
        require(not args.kind and args.value is None and not args.sense,
                "the Controller fixes the online goal, use --offline for independent replay")
        require(not args.model or args.model == Path(os.environ["RIFT_MPS"]),
                "the online goal uses the frozen MPS")
        current = Path(os.environ["RIFT_GOAL"]).parent
        require(current.is_symlink(), "no active Controller proof goal")
        target = int(os.readlink(current).removeprefix("issued-"))
        require(folder.is_dir(), "submit the directory containing Solution.lean")
        if args.draft:
            result = request("draft", pack(folder, draft=True), target=target)
            result["target"] = target
        else:
            if marker.is_file():
                previous = json.loads(read(marker))
                require(previous["model"] == os.environ["RIFT_MODEL_ID"] and previous["target"] == target,
                        "goal changed, recheck Solution.lean against the current Goal")
            result = request("verify", pack(folder), wait=args.wait, target=target)
    print(json.dumps(result))
    if result.get("status") in ("failed", "rejected"):
        sys.exit(1)


def host_job(action, source, args):
    with tempfile.TemporaryDirectory() as tmp:
        job = Replay(Path(tmp).resolve())
        if action == "input":
            job.input(source)
            with job.stage("targets/instance") as (folder, hit):
                if not hit:
                    job.publish(folder)
            return job.stats
        bundle = {"solution": ""} if args.proof == args.model else json.loads(read(args.proof))
        native = action == "native"
        if native:
            require(args.mode != "kernel" and set(bundle) == {"native"}, "invalid or disabled native task")
            bundle["solution"] = ""
            args.kind, args.value = "infeasible", None
        else:
            require(bundle.get("solution") == "", "a draft dependency request must not contain a solution")
        generate(job.base, source, args, bundle)
        job.build(bundle, native_only=native)
        if native:
            result = job.native()
            if job.native_diagnostics:
                result["diagnostics"] = job.native_diagnostics
            return result
        if action == "warm":
            job.challenge()
        return dict(job.stats, base=str(job.cache / "targets" / job.target), sense=args.sense)


def main():
    p = argparse.ArgumentParser(prog="rift proof")
    p.add_argument("action", choices=["verify", "native", "status"])
    p.add_argument("proof", type=Path, help="proof directory, task ID for status, or frozen bundle for offline replay")
    p.add_argument("--model", type=Path, default=os.getenv("RIFT_MPS"))
    p.add_argument("--kind", choices=["bound", "optimal", "infeasible", "unbounded"])
    p.add_argument("--value")
    p.add_argument("--sense", choices=["min", "max"])
    p.add_argument("--wait", action="store_true", help="wait for the Controller receipt")
    p.add_argument("--offline", action="store_true", help="independently replay without submitting")
    p.add_argument("--mode", choices=["kernel", "native", "solver"], default=os.getenv("RIFT_PROOF_MODE", "solver"))
    p.add_argument("--draft", action="store_true", help=argparse.SUPPRESS)
    args = p.parse_args()
    job_type = os.getenv("RIFT_HOST_STAGE")
    if job_type:
        require(os.getenv("RIFT_PROOF_CACHE"), "missing private cache")
        print(json.dumps(host_job(job_type, load_model(args.model), args)))
        return
    if not args.offline and os.getenv("RIFT_PROOF_CLIENT"):
        return online(args, os.environ["RIFT_PROOF_CLIENT"])
    require(args.action == "verify" and not args.draft, "this command needs an active session")
    require(args.kind and args.model, "supply --kind and --model")
    args.sense = args.sense or "min"
    source = load_model(args.model)
    bundle = pack(args.proof) if args.proof.is_dir() else json.loads(read(args.proof))
    with tempfile.TemporaryDirectory() as tmp:
        job = Replay(Path(tmp).resolve())
        facts = generate(job.base, source, args, bundle)
        job.build(bundle)
        def conditions():
            result = job.native() if "native" in bundle else None
            start = time.monotonic()
            receipts = job.broker(facts)
            job.stats["solver_ms"] = ms(start)
            return result, receipts

        if job.jobs > 1 and ("native" in bundle or facts) and parallel_ok():
            job.jobs = 1
            with ThreadPoolExecutor(1) as pool:
                pending = pool.submit(conditions)
                job.compare(bundle["solution"])
                native, receipts = pending.result()
        else:
            native, receipts = conditions()
            job.compare(bundle["solution"])
        level = "solver" if facts else ("native" if "native" in bundle else "kernel")
        print(json.dumps({"path": level, "sha256": hashlib.sha256(source).hexdigest(),
                          "kind": args.kind, "sense": args.sense, "value": args.value,
                          "facts": receipts, "native": native, "stages": job.stats}, separators=(",", ":")))


if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        sys.exit(f"RIFT proof rejected: {e}")
