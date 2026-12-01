#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: $0 HIGHS_1_15_1_SOURCE_DIRECTORY" >&2
    exit 2
fi

highs=$(cd "$1" && pwd -P)
cd "$(dirname "$0")/.."
cargo=${CARGO:-cargo}
host=$(rustc -vV | awk '/^host: / { print $2 }')
case "$host" in
    aarch64-apple-darwin) extension=dylib; soname=libhighs.1.dylib ;;
    x86_64-unknown-linux-gnu) extension=so; soname=libhighs.so.1 ;;
    *) echo "Unsupported release target $host" >&2; exit 1 ;;
esac

if [[ $(awk -F= '/^HIGHS_(MAJOR|MINOR|PATCH)=/ { print $2 }' "$highs/Version.txt" | paste -sd . -) != 1.15.1 ]]; then
    echo 'Packaging requires HiGHS 1.15.1' >&2
    exit 1
fi

checker=$("$cargo" build --release --locked --target "$host" -p rift -p rift-workers \
    --bin rift --bin rift-worker-highs --message-format=json-render-diagnostics |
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
build_root=$("$cargo" metadata --no-deps --format-version=1 --locked | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
bin_dir="$build_root/$host/release"
highs_build=${RIFT_HIGHS_BUILD_DIR:-"$build_root/highs-1.15.1-$host"}
cmake -S "$highs" -B "$highs_build" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=ON \
    -DBUILD_TESTING=OFF -DBUILD_EXAMPLES=OFF -DHIPO=OFF -DFAST_BUILD=ON \
    -DBUILD_CXX_EXE=ON -DCMAKE_INSTALL_LIBDIR=lib
cmake --build "$highs_build" --target highs highs-bin --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-4}"

version=$("$bin_dir/rift" --version | awk '{ print $2 }')
name="rift-v$version-$host"
mkdir -p dist
temporary=$(mktemp -d "$PWD/dist/.package.XXXXXX")
trap 'rm -rf "$temporary"' EXIT
stage="$temporary/$name"
installed_highs="$temporary/highs"
cmake --install "$highs_build" --prefix "$installed_highs"
mkdir -p "$stage/bin" "$stage/lib"
install -m 755 "$bin_dir/rift" "$bin_dir/rift-worker-highs" "$checker" "$installed_highs/bin/highs" "$stage/bin/"
install -m 755 "$installed_highs/lib/$soname" "$stage/lib/$soname"
ln -s "$soname" "$stage/lib/libhighs.$extension"
source_dir="$stage/share/rift/highs-source"
mkdir -p "$source_dir"
COPYFILE_DISABLE=1 tar -C "$highs" --exclude=.git --exclude=.DS_Store --exclude=build --exclude=_build -cf - . |
    tar -xf - -C "$source_dir"
wheel_cache=${RIFT_WHEEL_CACHE:-"$build_root/rift-wheel-cache"}
wheelhouse=$(python3 scripts/prepare-wheelhouse.py "$host" "$stage/share/rift/wheelhouse" "$wheel_cache" --uv-bin-dir "$stage/bin")
cp -R prompts schemas "$stage/"
cp LICENSE THIRD_PARTY_NOTICES README.md "$stage/"
printf '\n## MIPLIB 2017 Solution Checker (MIPcc26, MIT)\n\n' >> "$stage/THIRD_PARTY_NOTICES"
cat crates/rift-core/miplib/LICENSE >> "$stage/THIRD_PARTY_NOTICES"
printf '\n' >> "$stage/THIRD_PARTY_NOTICES"
printf '\nThe bundled Python wheels retain their original PyPI license files and metadata.\nWheel filenames and SHA-256 digests are in %s.\n' \
    "${wheelhouse#"$stage/"}/pypi.sha256" >> "$stage/THIRD_PARTY_NOTICES"
bash scripts/generate-codex-schemas.sh "$stage/schemas/codex"
"$cargo" metadata --format-version=1 --locked --filter-platform "$host" |
    python3 scripts/third-party-notices.py "$stage" "$highs"
env -u RIFT_HIGHS_LIBRARY -u HIGHS_HOME "$stage/bin/rift-worker-highs" --probe
env -u LD_LIBRARY_PATH -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "$stage/bin/highs" --version
"$stage/bin/rift-solchecker" --version
"$stage/bin/uv" --version
COPYFILE_DISABLE=1 tar -czf "$temporary/$name.tar.gz" -C "$temporary" "$name"
mv "$temporary/$name.tar.gz" "dist/$name.tar.gz"
printf '%s\n' "$PWD/dist/$name.tar.gz"
