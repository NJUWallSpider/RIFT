"""Install the pinned Lean profile once, outside of any solve or agent workspace."""
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
home = Path(sys.argv[1]).resolve()
home.mkdir(parents=True, exist_ok=True)
lock = (home / ".lock").open("a")
fcntl.flock(lock, fcntl.LOCK_EX)
env = os.environ.copy()
for k in ("LEAN_PATH", "LEAN_SRC_PATH", "LEAN_SYSROOT"):
    env.pop(k, None)
env["PATH"] += os.pathsep + str(Path.home() / ".elan/bin")


def run(*args, cwd=home, **kw):
    return subprocess.run(args, cwd=cwd, env=env, check=True, **kw)


for name in ("lean-toolchain", "lakefile.toml", "lake-manifest.json"):
    shutil.copyfile(HERE / name, home / name)
prefix = env.get("RIFT_LEAN_PREFIX")
if not prefix:
    prefix = run("lean", "--print-prefix", stdout=subprocess.PIPE, text=True).stdout.strip()
prefix = Path(prefix).resolve(strict=True)
env["PATH"] = str(prefix / "bin") + os.pathsep + env["PATH"]
version = run("lean", "--version", stdout=subprocess.PIPE, text=True).stdout
if not version.startswith("Lean (version 4.36.0,"):
    sys.exit("RIFT requires Lean 4.36.0")
for tool in ("lake", "leanc", "leanexport", "llvm-ar"):
    if not os.access(prefix / "bin" / tool, os.X_OK):
        sys.exit(f"missing {tool} in {prefix}/bin")
packages = json.loads((home / "lake-manifest.json").read_text())["packages"]
if "RIFT_MATHLIB" in env:
    deps = [Path(p).resolve() for p in env["RIFT_MATHLIB"].split(os.pathsep) if p and Path(p).is_dir()]
    src = next((p.parents[3] for p in deps if (p / "Mathlib.olean").is_file()), None)
    if not src:
        sys.exit("RIFT_MATHLIB lacks Mathlib.olean. Unset it to install the full pinned cache.")
    root = src.parent
else:
    root = home / ".lake/packages"
    src = root / "mathlib"
    run("lake", "exe", "cache", "get")
    deps = [root / p["name"] / ".lake/build/lib/lean" for p in packages]
    deps = [p for p in deps if p.is_dir()]
for spec in packages:
    repo = root / spec["name"]
    rev = run("git", "rev-parse", "HEAD", cwd=repo, text=True, stdout=subprocess.PIPE).stdout.strip()
    if rev != spec["rev"]:
        sys.exit(f"wrong revision of {repo}")
lib, native, imports = (home / d for d in ("lib", "native", "imports"))
for d in (lib, native, imports):
    d.mkdir(exist_ok=True)
env["LEAN_PATH"] = os.pathsep.join(map(str, [lib, *deps]))
run("lean", "--stdin", input=b"import Mathlib\n#check Finset.sum_comm\n")
for mod in ("RiftMPS", "NativeGate", "RiftModel", "RiftCP", "RiftPrelude", "Export", "InspectMPS"):
    shutil.copyfile(HERE / (mod + ".lean"), lib / (mod + ".lean"))
    c = ["-c", mod + ".c"] if mod in ("RiftMPS", "Export", "InspectMPS") else []
    run("lean", "-j2", "-o", mod + ".olean", *c, mod + ".lean", cwd=lib)
    if mod == "RiftMPS":
        run("leanc", "-O3", "-c", mod + ".c", "-o", mod + ".o", cwd=lib)
archive = native / "libRift.a"
# The gate and proof libraries are compile-time dependencies only.
archive.unlink(missing_ok=True)
run("llvm-ar", "rcs", archive, "RiftMPS.o", cwd=lib)
for mod in ("Export", "InspectMPS"):
    run("leanc", "-O3", mod + ".c", archive, "-o", native / mod, cwd=lib)

# Header snapshots contain absolute library paths. Build at the final location.
setup = {"name": "RiftScratch", "isModule": False, "imports": [
    {"module": "RiftPrelude", "isExported": True, "isMeta": False, "importAll": False}],
    "importArts": {}, "dynlibs": [], "plugins": [], "options": {}}
(imports / "setup.json").write_text(json.dumps(setup))
header = ["--setup=setup.json"]
sample = b"import RiftPrelude\nexample : 1 + 1 = 2 := by rfl\n"
features = {}
for key, checks in {
        "header": [([*header, "--incr-header-save=header"], b""),
                   ([*header, "--incr-load=header"], b"#check Finset.sum_comm\n")],
        "incremental": [(["--incr-save=a"], sample),
                        (["--incr-load=a", "--incr-save=b"], sample + b"#check Finset.sum_comm\n"),
                        (["--incr-load=b"], sample)]}.items():
    try:
        for args, text in checks:
            run("lean", "-j2", *args, "--stdin", input=text, cwd=imports, timeout=30)
        features[key] = True
    except (OSError, subprocess.SubprocessError) as error:
        print(f"{key} snapshot unavailable: {error}", file=sys.stderr)
        features[key] = False
for f in imports.iterdir():
    if f.name.split(".")[0] in ("a", "b"):
        f.unlink()
profile = dict(prefix=str(prefix), mathlib=os.pathsep.join(map(str, deps)), src=str(src),
               lib=str(lib), **features)
(home / "profile.tmp").write_text(json.dumps(profile))
os.replace(home / "profile.tmp", home / "profile.json")
