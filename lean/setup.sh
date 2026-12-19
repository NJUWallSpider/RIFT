#!/bin/sh
# Install the pinned Lean library and Mathlib for Adaptive and host binding.
set -eu
cd "$(dirname "$0")"
case "$(uname -s)" in
    Darwin) default="$HOME/Library/Application Support/rift" ;;
    *) default="${XDG_DATA_HOME:-$HOME/.local/share}/rift" ;;
esac
project="${RIFT_DATA_DIR:-$default}/lean/4.36.0"
mkdir -p "$project/RIFT/Solver"
rm -f "$project/.rift-built"
cp lean-toolchain lakefile.toml lake-manifest.json "$project/"
install -m 444 RIFT.lean solver.py "$project/"
install -m 444 RIFT/*.lean "$project/RIFT/"
install -m 444 RIFT/Solver/*.lean "$project/RIFT/Solver/"
cd "$project"
if [ ! -f .lake/packages/mathlib/.lake/build/lib/lean/Mathlib.olean ]; then
    lake exe cache get
fi
lake env lean --version
lake build RIFT
printf 'import RIFT\n#check RIFT.expand_mip_correct\n#check RIFT.HiGHS.solve\n#check RIFT.CPSAT.solve\n' | lake env lean --stdin
# Reuse only a complete build. The host also checks each embedded source before copying.
touch .rift-built
