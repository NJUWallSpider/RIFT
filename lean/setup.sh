#!/bin/sh
# Install the pinned Lean library and Mathlib for Adaptive and host binding.
set -eu
cd "$(dirname "$0")"
unset LEAN_PATH LEAN_SYSROOT
if [ -n "${RIFT_LEAN_PREFIX:-}" ]; then
    export PATH="$RIFT_LEAN_PREFIX/bin:$PATH"
elif [ -n "${ELAN_HOME:-}" ] && [ -x "$ELAN_HOME/bin/lake" ]; then
    export PATH="$ELAN_HOME/bin:$PATH"
fi
case "$(uname -s)" in
    Darwin) default="$HOME/Library/Application Support/rift" ;;
    *) default="${XDG_DATA_HOME:-$HOME/.local/share}/rift" ;;
esac
project="${RIFT_DATA_DIR:-$default}/lean/4.36.0"
mkdir -p "$project/RIFT/Solver"
rm -f "$project/.rift-built"
cp lean-toolchain lakefile.toml lake-manifest.json mathlib-roots "$project/"
install -m 444 RIFT.lean Export.lean solver.py "$project/"
install -m 444 RIFT/*.lean "$project/RIFT/"
install -m 444 RIFT/Solver/*.lean "$project/RIFT/Solver/"
cd "$project"
# On high-core-count hosts, parallel cache extraction can exceed a shell's
# default open-file limit. Scope both settings to this installation only.
case "$(ulimit -Sn)" in
    unlimited) ;;
    *) if [ "$(ulimit -Sn)" -lt 8192 ]; then
           ulimit -Sn 8192 2>/dev/null || ulimit -Sn "$(ulimit -Hn)" 2>/dev/null || true
       fi ;;
esac
# Keep Mathlib's post-update hook from fetching the entire library.
export MATHLIB_NO_CACHE_ON_UPDATE=1
lib=.lake/packages/mathlib/.lake/build/lib/lean
set --
missing=0
while IFS= read -r module; do
    set -- "$@" "$module"
    test -s "$lib/$(printf '%s' "$module" | tr . /).olean" || missing=1
done < mathlib-roots
[ "$#" -gt 0 ] || { echo "Empty Mathlib root list" >&2; exit 1; }
if [ "$missing" -eq 1 ] || ! cmp -s mathlib-roots .rift-mathlib || [ -f .rift-cache-pending ]; then
    touch .rift-cache-pending
    RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-8}" lake exe cache get "$@"
    # Load every root before recording success, including the optional tactics.
    sed 's/^/import /' mathlib-roots | lake env lean --stdin
    cp mathlib-roots .rift-mathlib
    rm -f .rift-cache-pending
fi
version=$(lake env lean --version)
echo "$version"
case "$version" in
    "Lean (version 4.36.0,"*) ;;
    *) echo 'RIFT requires Lean 4.36.0' >&2; exit 1 ;;
esac
lake build RIFT RIFT.NativeChecks rift-export

# Exercise code generation, the platform linker and plugin loading before
# publishing the executable. Only this trusted probe runs outside the sandbox.
probe=$(mktemp -d "$PWD/.probe.XXXXXXXX")
trap 'rm -rf "$probe"' EXIT
cat > "$probe/Probe.lean" <<'LEAN'
import RIFT
open RIFT
def probeModel : Model (Fin 1) where
  index := .fin 1
  column _ := ⟨"x", .binary⟩
  objective := ⟨.min, Affine.var 0⟩
LEAN
binary="$PWD/.lake/build/bin/rift-export"
lake env sh -ec '
    cd "$1"
    export LEAN_PATH="$LEAN_PATH:$PWD" RIFT_NATIVE_TMP="$PWD"
    lean -o Probe.olean Probe.lean
    "$2" Probe probeModel > model.jsonl
    test -s model.jsonl && test -s loaded
' sh "$probe" "$binary"

# Keep active sessions on their exact executable, even across a reinstall.
case "$(uname -s)" in
    Darwin) hash=$(shasum -a 256 "$binary") ;;
    *) hash=$(sha256sum "$binary") ;;
esac
hash=${hash%% *}
mkdir -p "native/$hash"
install -m 555 "$binary" "$probe/rift-export"
mv -f "$probe/rift-export" "native/$hash/rift-export"
printf '%s\n' "$hash" > "$probe/built"
mv -f "$probe/built" .rift-built
