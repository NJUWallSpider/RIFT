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
install -m 444 RIFT/Sparse.lean "$project/RIFT/"
cd "$project"
if [ ! -f .lake/packages/mathlib/.lake/build/lib/lean/Mathlib.olean ]; then
    lake exe cache get
fi
lake env lean --version
lake build RIFT.Sparse
printf 'import RIFT.Sparse\nimport Mathlib\n#check RIFT.Sparse\n#check Nat.add_comm\n' | lake env lean --stdin
