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

workers=(rift-worker-highs rift-worker-scip rift-worker-gurobi rift-worker-copt)
binaries=(--bin rift)
for worker in "${workers[@]}"; do
    binaries+=(--bin "$worker")
done
checker=$("$cargo" build --release --locked --target "$host" -p rift -p rift-workers \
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
for worker in "${workers[@]}"; do
    install -m 755 "$bin_dir/$worker" "$stage/bin/"
done
cp -R prompts schemas "$stage/"
cp LICENSE THIRD_PARTY_NOTICES README.md dependencies.json pyproject.toml uv.lock .python-version "$stage/"
printf '\n## MIPLIB 2017 Solution Checker (MIPcc26, MIT)\n\n' >> "$stage/THIRD_PARTY_NOTICES"
cat crates/rift-core/miplib/LICENSE >> "$stage/THIRD_PARTY_NOTICES"
printf '\n' >> "$stage/THIRD_PARTY_NOTICES"
bash scripts/generate-codex-schemas.sh "$stage/schemas/codex"
"$cargo" metadata --format-version=1 --locked --filter-platform "$host" \
    --features rift-workers/scip,rift-workers/gurobi,rift-workers/copt |
    python3 scripts/third-party-notices.py "$stage"
COPYFILE_DISABLE=1 tar -czf "$temporary/$name.tar.gz" -C "$temporary" "$name"
mv "$temporary/$name.tar.gz" "dist/$name.tar.gz"
printf '%s\n' "$PWD/dist/$name.tar.gz"
