import email
from pathlib import Path
import runpy
import sys
from zipfile import ZipFile


links, requested, bundled_pip = sys.argv[1:]
if bundled_pip:
    sys.path.insert(0, bundled_pip)
from pip._vendor.packaging.requirements import Requirement


for wheel in Path(links).iterdir():
    with ZipFile(wheel) as archive:
        entries = [item for item in archive.infolist() if item.filename.endswith(".dist-info/METADATA")]
        if len(entries) != 1 or entries[0].file_size > 1024**2:
            raise SystemExit(f"invalid wheel metadata for {wheel.name}")
        metadata = email.message_from_bytes(archive.read(entries[0]))
        for dependency in metadata.get_all("Requires-Dist", []):
            if Requirement(dependency).url is not None:
                raise SystemExit(f"direct URL dependency in {wheel.name}")

sys.argv = [
    "pip", "--isolated", "--disable-pip-version-check", "--no-cache-dir", "install",
    "--no-index", "--only-binary=:all:", "--ignore-installed", "--upgrade",
    "--find-links", links, "--target", ".rift-python", requested,
]
runpy.run_module("pip", run_name="__main__")
