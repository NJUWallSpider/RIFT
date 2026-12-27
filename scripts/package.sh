#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 0 ]]; then
    echo "Usage: $0" >&2
    exit 2
fi

cd "$(dirname "$0")/.."
cargo=${CARGO:-cargo}
host=$(rustc -vV | awk '/^host: / { print $2 }')
case "$host" in
    aarch64-apple-darwin | x86_64-unknown-linux-gnu) ;;
    *) echo "Unsupported release target $host" >&2; exit 1 ;;
esac

# Keep developer home paths out of diagnostics embedded in distributed binaries.
# Preserve user-supplied compiler flags for custom builds.
if [[ -z "${RUSTFLAGS:-}${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
    export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home/builder"
    CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
    CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"--remap-path-prefix=$(rustc --print sysroot)=/rust"
    CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"--remap-path-prefix=$PWD=/rift"
fi
workers=(rift-worker-highs rift-worker-scip rift-worker-gurobi rift-worker-copt)
binaries=(--bin rift)
for worker in "${workers[@]}"; do
    binaries+=(--bin "$worker")
done
checker=$(RIFT_PACKAGE_BUILD=1 "$cargo" build --release --locked --target "$host" -p rift -p rift-workers \
    --features rift-workers/scip,rift-workers/gurobi,rift-workers/copt \
    "${binaries[@]}" --message-format=json-render-diagnostics |
    python3 -c '
import json, sys
for line in sys.stdin:
    message = json.loads(line)
    if message.get("reason") == "build-script-executed":
        checker = dict(message["env"]).get("RIFT_BUILT_SOLCHECKER")
        if checker:
            print(checker)
')
test -x "$checker"
case "$host" in
    aarch64-apple-darwin)
        linked=$(otool -L "$checker" | awk 'NR > 1 { print $1 }')
        ;;
    x86_64-unknown-linux-gnu)
        linked=$(readelf -d "$checker" | awk '/\(NEEDED\)/ { print $NF }' | tr -d '[]')
        ;;
esac
for library in gmp z; do
    if ! grep -Eq "(^|/)lib${library}((\.[0-9]+)*\.dylib|\.so(\.[0-9]+)*)$" <<< "$linked"; then
        echo "The release checker must dynamically link lib${library}; install its shared development library." >&2
        exit 1
    fi
done
build_root=$("$cargo" metadata --no-deps --format-version=1 --locked | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
bin_dir="$build_root/$host/release"

version=$("$bin_dir/rift" --version | awk '{ print $2 }')
name="rift-v$version-$host"
mkdir -p dist
temporary=$(mktemp -d "$PWD/dist/.package.XXXXXX")
trap 'rm -rf "$temporary"' EXIT
stage="$temporary/$name"
mkdir -p "$stage/bin"
install -m 755 "$bin_dir/rift" "$checker" "$stage/bin/"
install -m 755 rift install.sh "$stage/"
for worker in "${workers[@]}"; do
    install -m 755 "$bin_dir/$worker" "$stage/bin/"
done
mkdir -p "$stage/prompts" "$stage/schemas" "$stage/third-party-licenses/gmp"
mkdir -p "$stage/examples" "$stage/docs/assets" "$stage/brand/logos"
install -m 644 prompts/*.md "$stage/prompts/"
install -m 644 schemas/README.md schemas/*.json "$stage/schemas/"
install -m 644 examples/{first,demand,ranged}.mps "$stage/examples/"
install -m 644 docs/{installation,installation.zh-CN,windows,windows.zh-CN,configuration,architecture,modeling,result-semantics,reproducibility}.md docs/plot-benchmark.py "$stage/docs/"
install -m 644 docs/assets/{markshare2.gif,markshare2-zh.gif,benchmark-cumulative.svg,benchmark-cumulative.csv} "$stage/docs/assets/"
install -m 644 brand/logos/rift-horizontal-on-{dark,light}.svg "$stage/brand/logos/"
mkdir -p "$stage/lean/RIFT/Solver" "$stage/lean/tests" "$stage/lean/agent"
install -m 644 lean/agent/*.lean lean/agent/README.md "$stage/lean/agent/"
install -m 444 lean/RIFT.lean lean/Replay.lean lean/Export.lean lean/mathlib_cache.py lean/bind.py lean/solver.py "$stage/lean/"
install -m 444 lean/RIFT/*.lean "$stage/lean/RIFT/"
install -m 444 lean/RIFT/Solver/*.lean "$stage/lean/RIFT/Solver/"
install -m 644 lean/tests/*.lean lean/tests/run.py lean/tests/replay.py "$stage/lean/tests/"
install -m 644 lean/lean-toolchain lean/lakefile.toml lean/lake-manifest.json lean/mathlib-roots "$stage/lean/"
install -m 755 lean/setup.sh "$stage/lean/"
cp LICENSE NOTICE THIRD_PARTY_NOTICES README.md README.zh-CN.md CITATION.cff CHANGELOG.md CONTRIBUTING.md \
    SECURITY.md dependencies.json pyproject.toml uv.lock rust-toolchain.toml .python-version "$stage/"
install -m 644 crates/rift-core/miplib/LICENSE "$stage/third-party-licenses/MIPLIB-MIT.txt"
install -m 644 scripts/licenses/codex-NOTICE.txt "$stage/third-party-licenses/Codex-NOTICE.txt"
install -m 644 scripts/licenses/z3-MIT.txt "$stage/third-party-licenses/Z3-MIT.txt"
install -m 644 scripts/licenses/gmp/{COPYING.LESSERv3,COPYINGv3} "$stage/third-party-licenses/gmp/"
install -m 644 "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" \
    "$stage/third-party-licenses/Rust-stdlib.html"
bash scripts/generate-codex-schemas.sh "$stage/schemas/codex"
"$cargo" metadata --format-version=1 --locked --filter-platform "$host" \
    --features rift-workers/scip,rift-workers/gurobi,rift-workers/copt |
    python3 scripts/third-party-notices.py "$stage"
COPYFILE_DISABLE=1 tar -czf "$temporary/$name.tar.gz" -C "$temporary" "$name"
mv "$temporary/$name.tar.gz" "dist/$name.tar.gz"
printf '%s\n' "$PWD/dist/$name.tar.gz"
