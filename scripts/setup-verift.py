"""Build the locked local VERIFT sources against RIFT's installed dependencies."""
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def run(*args, **kw):
    return subprocess.run(args, check=True, **kw)


def lean_environment(project, source, out):
    root = project / "lean"
    prefix = os.getenv("VERIFT_LEAN_PREFIX")
    env = dict(os.environ)
    env["PATH"] += os.pathsep + str(Path.home()/".elan/bin")
    if not prefix:
        # elan reads the revision from the verified lean-toolchain.
        if not shutil.which("lean", path=env["PATH"]):
            raise RuntimeError("install elan or set VERIFT_LEAN_PREFIX")
        prefix = subprocess.check_output(["lean", "--print-prefix"], cwd=root,
                                         env=env, text=True).strip()
    lean = Path(prefix).resolve(strict=True)
    env["PATH"] = str(lean/"bin") + os.pathsep + env["PATH"]
    packages = Path(os.getenv("VERIFT_PACKAGES", source/"lean/.lake/packages"))
    if not packages.is_dir():
        # Only fetch the revisions in the signed-off source manifest.
        manifest = json.loads((root/"lake-manifest.json").read_bytes())
        for spec in manifest["packages"]:
            repo = root / ".lake/packages" / spec["name"]
            run("git", "init", "-q", repo)
            run("git", "remote", "add", "origin", spec["url"], cwd=repo)
            run("git", "fetch", "--depth=1", "origin", spec["rev"], cwd=repo)
            run("git", "checkout", "--quiet", "--detach", spec["rev"], cwd=repo)
        env["MATHLIB_NO_CACHE_ON_UPDATE"] = "1"
        imports = {line.split()[-1] for f in root.glob("Verift/**/*.lean")
                   for line in f.read_text().splitlines() if "import Mathlib" in line}
        if imports:
            run("lake", "exe", "cache", "get", *sorted(imports), cwd=root, env=env)
        run("lake", "build", "Verift", cwd=root, env=env)
        packages = out / "packages"
        (root/".lake/packages").rename(packages)
        (root/".lake/packages").symlink_to(packages)
    else:
        packages = packages.resolve(strict=True)
        (out / "packages").symlink_to(packages)
    (out / "lean").symlink_to(lean)
    return lean, packages


def install(root, deps, source, home, uv, target):
    lock = root / "dependencies.json"
    pins = json.loads(lock.read_bytes())
    platform = pins["targets"][target]
    python = deps / "python/bin/python3"
    highs = (deps / "highs" / platform["archives"]["highs"]["library"]).resolve(strict=True)
    home.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=home.parent) as tmp:
        work = Path(tmp)
        out = work / "install"
        out.mkdir(mode=0o700)
        project = work / "verift"
        checks = root / "scripts/verift-source.sha256"
        for line in checks.read_text().splitlines():
            expected, name = line.split("  ", 1)
            dest = project / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source / name, dest)
            if digest(dest) != expected:
                raise ValueError(f"unapproved VERIFT source: {name}")
        lean, packages = lean_environment(project, source, out)
        (out/"highs-library").symlink_to(highs)
        shutil.copyfile(lock, out/"dependencies.json")
        wheels = []
        for spec in (pins["wheels"] | platform["wheels"]).values():
            wheel = deps / "wheelhouse" / spec["url"].split("/")[-1]
            if digest(wheel) != spec["sha256"]:
                raise ValueError(f"invalid RIFT wheel {wheel}")
            wheels.append(wheel)
        venv = out / ".venv"
        run(uv, "venv", "--no-config", "--offline", "--python", python, venv)
        run(uv, "pip", "install", "--no-config", "--offline", "--no-index", "--no-deps",
            "--no-build", "--python", venv/"bin/python", *wheels)
        (out / "site").symlink_to(next((venv/"lib").glob("python*/site-packages")).relative_to(out))
        package = out / "site/verift"
        shutil.copytree(project / "python/verift", package)
        env = dict(os.environ, VERIFT_RIFT_LOCK=str(lock), PYO3_PYTHON=str(python))
        env.pop("CARGO_TARGET_DIR", None)
        def build(*args):
            run("cargo", "build", "--locked", "--release", *args, cwd=project, env=env)
        build("--bin", "verift", "--features", "rift-client")
        staged = project / "python/verift/_bin/verift"
        staged.parent.mkdir()
        shutil.copy2(project / "target/release/verift", staged)
        (package / "_bin").mkdir()
        binary = package / "_bin/verift"
        shutil.copy2(staged, binary)
        env["PYO3_BUILD_EXTENSION_MODULE"] = "1"
        if sys.platform == "darwin":
            env["RUSTFLAGS"] = "-C link-arg=-undefined -C link-arg=dynamic_lookup"
        build("-p", "verift-python")
        native = package / "_native.abi3.so"
        shutil.copy2(project / "target/release" / ("lib_native.so" if sys.platform=="linux" else "lib_native.dylib"), native)
        launch = dict(PATH="/usr/bin:/bin", HOME=str(work), VERIFT_STATE_DIR=str(work/"state"),
                      VERIFT_LEAN_PREFIX=str(lean), VERIFT_PACKAGES=str(packages),
                      VERIFT_HIGHS_LIBRARY=str(highs),
                      VERIFT_SOLVER_LIBS=str((out/"site/ortools/.libs").resolve()))
        if sys.platform == "linux":
            bwrap = Path(os.environ.get("COMPARATOR_BWRAP") or shutil.which("bwrap") or "/usr/bin/bwrap").resolve(strict=True)
            (out / "bwrap").symlink_to(bwrap)
            launch["COMPARATOR_BWRAP"] = str(bwrap)
        probe = subprocess.run([binary.resolve(), "--json", "doctor"], cwd=out, env=launch, stdout=subprocess.PIPE)
        doctor = json.loads(probe.stdout)
        if probe.returncode:
            raise ValueError(f"VERIFT doctor: {str(doctor)[:1800]}")
        print(doctor["kernel"], doctor["solvers"], file=sys.stderr)
        if (doctor["kernel"]["status"] != "ready" or
                any(doctor["solvers"][key]["status"] != "ready"
                    for key in ("cp-sat", "highs"))):
            raise ValueError("VERIFT kernel or shared solver probe failed")
        doctor["rift"] = dict(lock=digest(lock), sources=digest(checks), binary=digest(binary),
                              native=digest(native), highs=digest(highs),
                              ortools={str(f.relative_to(out/"site")): digest(f)
                                       for name in ("ortools/.libs", "ortools.libs")
                                       for f in (out/"site"/name).glob("*") if f.is_file()})
        (out / "doctor.json").write_text(json.dumps(doctor))
        out.rename(home)


if __name__ == "__main__":
    install(*map(lambda p: Path(p).absolute(), sys.argv[1:6]), sys.argv[6])
