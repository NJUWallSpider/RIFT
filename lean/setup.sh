#!/bin/sh
# Install the pinned project once for both Codex sessions. No VERIFT dependency.
set -eu
cd "$(dirname "$0")"
case "$(uname -s)" in
    Darwin) default="$HOME/Library/Application Support/rift" ;;
    *) default="${XDG_DATA_HOME:-$HOME/.local/share}/rift" ;;
esac
project="${RIFT_DATA_DIR:-$default}/lean/4.36.0"
mkdir -p "$project"
cp lean-toolchain lakefile.toml lake-manifest.json "$project/"
cd "$project"
if [ ! -f .lake/packages/mathlib/.lake/build/lib/lean/Mathlib.olean ]; then
    lake exe cache get
fi
lake env lean --version
printf 'import Mathlib\n#check Nat.add_comm\n' | lake env lean --stdin
