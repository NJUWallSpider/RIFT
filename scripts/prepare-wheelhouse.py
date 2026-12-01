#!/usr/bin/env python3
"""Stage checked, prebuilt PyPI wheels for one release target."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import shutil
from tempfile import NamedTemporaryFile
from urllib.error import URLError
from urllib.parse import urlsplit
from urllib.request import urlopen
from zipfile import ZipFile


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def fetch(wheel, cache):
    url = urlsplit(wheel["url"])
    filename = Path(url.path).name
    if url.scheme != "https" or url.netloc != "files.pythonhosted.org" or not filename.endswith(".whl"):
        raise ValueError(f"invalid PyPI wheel URL {url.geturl()}")
    expected = wheel["sha256"]
    destination = cache / expected / filename
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.is_file() and sha256(destination) == expected:
        return destination
    for attempt in range(3):
        with NamedTemporaryFile(dir=destination.parent, delete=False) as output:
            temporary = Path(output.name)
        try:
            with temporary.open("wb") as output:
                with urlopen(url.geturl(), timeout=45) as source:
                    shutil.copyfileobj(source, output, length=1 << 20)
            if sha256(temporary) != expected:
                raise ValueError(f"SHA-256 mismatch for {filename}")
            temporary.replace(destination)
            return destination
        except (URLError, TimeoutError, ValueError) as error:
            if attempt == 2:
                raise RuntimeError(f"could not fetch {filename}") from error
        finally:
            temporary.unlink(missing_ok=True)
    raise AssertionError("unreachable")


def stage_uv(entry, cache, bin_dir, notices):
    wheel = fetch(entry, cache)
    name, version, _ = wheel.name.split("-", 2)
    dist = f"{name}-{version}"
    notices.mkdir(parents=True, exist_ok=True)
    with ZipFile(wheel) as archive:
        executable = bin_dir / "uv"
        with archive.open(f"{dist}.data/scripts/uv") as source, executable.open("wb") as output:
            shutil.copyfileobj(source, output)
        executable.chmod(0o755)
        for member in ("licenses/LICENSE-APACHE", "licenses/LICENSE-MIT", "sboms/uv.cyclonedx.json"):
            (notices / Path(member).name).write_bytes(archive.read(f"{dist}.dist-info/{member}"))
    (notices / "pypi.sha256").write_text(f"{entry['sha256']}  {wheel.name}\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target")
    parser.add_argument("destination", type=Path)
    parser.add_argument("cache", type=Path)
    parser.add_argument("--uv-bin-dir", type=Path)
    args = parser.parse_args()
    catalog = json.loads(Path(__file__).with_name("wheels.json").read_text())
    target = catalog["targets"][args.target]
    wheels = catalog["common"] + target["wheels"]
    directory = args.destination / target["python"]
    directory.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(max_workers=5) as pool:
        files = list(pool.map(lambda wheel: fetch(wheel, args.cache), wheels))
    for source in files:
        shutil.copyfile(source, directory / source.name)
    (directory / "pypi.sha256").write_text(
        "".join(f"{entry['sha256']}  {file.name}\n" for entry, file in zip(wheels, files))
    )
    if args.uv_bin_dir is not None:
        stage_uv(target["uv"], args.cache, args.uv_bin_dir, args.destination.parent / "uv")
    print(directory)


if __name__ == "__main__":
    main()
