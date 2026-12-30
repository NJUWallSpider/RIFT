#!/usr/bin/env python3
"""Copy or verify the source files shipped alongside RIFT's native binaries."""
import argparse
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Only ship user-facing material. Native binaries, generated schemas and
# third-party notices are built separately and checked during native CI.
FILES = {
    0o755: "rift install.sh lean/setup.sh",
    0o444: """
        lean/RIFT.lean lean/Replay.lean lean/Export.lean lean/RIFT/*.lean
        lean/RIFT/Solver/*.lean lean/mathlib_cache.py lean/bind.py lean/solver.py
    """,
    0o644: """
        LICENSE NOTICE THIRD_PARTY_NOTICES README.md README.zh-CN.md CITATION.cff
        CHANGELOG.md CONTRIBUTING.md SECURITY.md dependencies.json pyproject.toml
        uv.lock rust-toolchain.toml .python-version prompts/*.md schemas/README.md
        examples/read-results.py examples/results/*.json
        schemas/*.json examples/first.mps examples/demand.mps examples/ranged.mps
        docs/installation.md docs/installation.zh-CN.md docs/windows.md docs/windows.zh-CN.md
        docs/configuration.md docs/architecture.md docs/modeling.md docs/result-semantics.md
        docs/reproducibility.md docs/plot-benchmark.py docs/assets/markshare2.gif
        docs/assets/markshare2-zh.gif docs/assets/benchmark-cumulative.svg
        docs/assets/benchmark-cumulative.csv brand/logos/rift-horizontal-on-dark.svg
        brand/logos/rift-horizontal-on-light.svg lean/agent/*.lean lean/agent/README.md
        lean/tests/*.lean lean/tests/run.py lean/tests/replay.py lean/lean-toolchain
        lean/lakefile.toml lean/lake-manifest.json lean/mathlib-roots
    """,
}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def sources():
    entries = {}
    for mode, patterns in FILES.items():
        for pattern in patterns.split():
            matches = sorted(ROOT.glob(pattern))
            require(matches, f"Missing release input: {pattern}")
            for path in matches:
                relative = path.relative_to(ROOT)
                require(path.is_file() and not path.is_symlink(), f"Expected a file: {relative}")
                require(relative not in entries, f"Duplicate release input: {relative}")
                entries[relative] = mode
    return entries


def check_links(files):
    for relative in files:
        if relative.suffix != ".md":
            continue
        path = ROOT / relative
        for link in re.findall(r"\]\(([^)# ]+)", path.read_text(encoding="utf-8")):
            if "://" in link or link.startswith("mailto:"):
                continue
            target = (path.parent / link).resolve().relative_to(ROOT)
            require(target in files, f"{relative} links to an unpackaged file: {link}")


def check_versions():
    def read(name):
        return (ROOT / name).read_text(encoding="utf-8")

    version = re.search(r'^version = "([^"]+)"', read("Cargo.toml"), re.M)[1]
    for name in ["pyproject.toml", "CITATION.cff"]:
        require(re.search(r'^version[ :=]+"([^"]+)"', read(name), re.M)[1] == version, name)
    for name, packages in [("Cargo.lock", ["rift", "rift-core", "rift-workers"]),
                          ("uv.lock", ["rift-adaptive"])]:
        for package in packages:
            require(f'name = "{package}"\nversion = "{version}"' in read(name), f"{name}: {package}")
    require(f"## [{version}]\n" in read("CHANGELOG.md"), "Missing changelog entry")
    for name in ["README.md", "README.zh-CN.md", "docs/reproducibility.md",
                 "docs/installation.md", "docs/installation.zh-CN.md", "docs/windows.md",
                 "docs/windows.zh-CN.md"]:
        text = read(name)
        links = re.findall(r"releases/(?:tag|download)/v([^/\s)]+)", text)
        archives = re.findall(r"rift-v(.+?)-(?:aarch64|x86_64|\$target)", text)
        require(links and all(v == version for v in links + archives),
                f"{name} must point at release v{version}")


def main():
    args = argparse.ArgumentParser(description=__doc__)
    group = args.add_mutually_exclusive_group()
    group.add_argument("--copy", type=Path)
    group.add_argument("--check", type=Path)
    cli = args.parse_args()
    files = sources()
    check_links(files)
    check_versions()
    for name, mode in files.items():
        source = ROOT / name
        if cli.copy:
            dest = cli.copy / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            require(not dest.exists(), f"Destination already exists: {dest}")
            shutil.copyfile(source, dest)
            dest.chmod(mode)
        if cli.check:
            dest = cli.check / name
            require(dest.is_file() and not dest.is_symlink(), f"Missing from package: {name}")
            original, packaged = source.read_bytes(), dest.read_bytes()
            if name == Path("THIRD_PARTY_NOTICES"):
                # third-party-notices.py appends the target's linked Rust dependencies.
                require(packaged.startswith(original), "Missing RIFT third-party notices")
                appended = packaged[len(original):]
                for crate in (b"clap", b"tokio"):
                    require(b"\n## " + crate + b" " in appended, f"Missing notice for {crate.decode()}")
            else:
                require(packaged == original, f"Content mismatch: {name}")
            require(dest.stat().st_mode & 0o777 == mode, f"Mode mismatch: {name}")
    if cli.check:
        for name in ["bin/rift", "bin/rift-solchecker", "bin/rift-worker-highs",
                     "bin/rift-worker-scip", "bin/rift-worker-gurobi", "bin/rift-worker-copt",
                     "examples/first.mps", "examples/read-results.py", "examples/results/timeout-unproved-gap.json",
                     "schemas/report-v3.json", "schemas/result-v3.json", "schemas/result-v4.json",
                     "schemas/codex/JSONRPCRequest.json", "lean/setup.sh", "lean/Replay.lean",
                     "docs/installation.md", "docs/installation.zh-CN.md", "THIRD_PARTY_NOTICES"]:
            require((cli.check / name).stat().st_size, f"Missing required file: {name}")
        require(not (cli.check / "docs/planning").exists(), "Unexpected internal planning files")


if __name__ == "__main__":
    main()
