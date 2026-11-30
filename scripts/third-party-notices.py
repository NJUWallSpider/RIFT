import json
from pathlib import Path
import shutil
import sys


def notices(directory):
    prefixes = ("license", "copying", "notice", "copyright", "unlicense")
    return sorted(
        path for path in directory.iterdir()
        if path.is_file() and path.name.lower().startswith(prefixes)
    )


def main(release, highs):
    metadata = json.load(sys.stdin)
    packages = {package["id"]: package for package in metadata["packages"]}
    graph = {node["id"]: node["deps"] for node in metadata["resolve"]["nodes"]}
    roots = {key for key, package in packages.items() if package["name"] in {"rift", "rift-workers"}}
    pending = list(roots)
    used = set()
    while pending:
        package = pending.pop()
        if package in used:
            continue
        used.add(package)
        pending.extend(
            dep["pkg"] for dep in graph[package]
            if any(kind["kind"] is None for kind in dep["dep_kinds"])
        )

    with (release / "THIRD_PARTY_NOTICES").open("a", encoding="utf-8") as output:
        def append(title, paths):
            print(f"\n## {title}", file=output)
            for path in paths:
                print(f"\n{path.name}\n", file=output)
                print(path.read_text(encoding="utf-8"), file=output)

        append("HiGHS 1.15.1 (MIT and third-party notices)", [
            highs / "LICENSE.txt",
            highs / "THIRD_PARTY_NOTICES.md",
            *sorted(
                path for directory in (highs / "extern").iterdir() if directory.is_dir()
                for path in notices(directory)
            ),
        ])

        for key in sorted(used, key=lambda key: (packages[key]["name"], packages[key]["version"])):
            package = packages[key]
            if package["source"] is None:
                continue
            title = f'{package["name"]} {package["version"]}'
            directory = Path(package["manifest_path"]).parent
            paths = notices(directory)
            if not paths and package["name"] in ("objc2-core-foundation", "objc2-io-kit"):
                paths = [Path(__file__).parent / "licenses" / "objc2-MIT.txt"]
            if not paths or not package["license"]:
                raise RuntimeError(f"missing license texts for {title}")
            append(f'{title} ({package["license"]})', paths)
            if package["license"] == "MPL-2.0":
                name = f'{package["name"]}-{package["version"]}'
                shutil.copytree(
                    directory, release / "third-party-source" / name,
                    ignore=shutil.ignore_patterns(".cargo-ok", ".cargo_vcs_info.json"),
                )


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
