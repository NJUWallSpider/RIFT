"""Package only the files covered by the two manifests built into rift."""
import hashlib
from pathlib import Path
import sys


def stage(source, dest):
    if not source.is_dir():
        sys.exit("Set RIFT_VERIFT_SOURCE to the matching VERIFT checkout")
    for kind in ("source", "skill"):
        manifest = Path(__file__).with_name(f"verift-{kind}.sha256")
        for entry in manifest.read_text().splitlines():
            digest, name = entry.split("  ", 1)
            if Path(name).is_absolute() or ".." in Path(name).parts:
                sys.exit(f"Invalid VERIFT manifest entry {name}")
            data = (source / name).read_bytes()
            if hashlib.sha256(data).hexdigest() != digest:
                sys.exit(f"VERIFT {kind} checksum mismatch for {name}")
            path = dest / name
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("xb") as output:
                output.write(data)


if __name__ == "__main__":
    stage(*map(Path, sys.argv[1:]))
