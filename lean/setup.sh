#!/bin/sh
# Install the pinned project once for both Codex sessions. No VERIFT dependency.
set -eu
cd "$(dirname "$0")"
case "$(uname -s)" in
    Darwin) default="$HOME/Library/Application Support/rift" ;;
    *) default="${XDG_DATA_HOME:-$HOME/.local/share}/rift" ;;
esac
project="${RIFT_DATA_DIR:-$default}/lean/4.36.0"
mkdir -p "$project/RIFT"
cp lean-toolchain lakefile.toml lake-manifest.json "$project/"
install -m 444 RIFT/*.lean "$project/RIFT/"
cd "$project"
if [ ! -f .lake/packages/mathlib/.lake/build/lib/lean/Mathlib.olean ]; then
    lake exe cache get
fi
lake env lean --version
lake build RIFT.Goals
printf 'import RIFT.Goals\nimport Mathlib\n#check RIFT.globalBound\n#check RIFT.infeasible\n#check RIFT.unbounded\n' | lake env lean --stdin
