#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: $0 OUTPUT_DIRECTORY" >&2
    exit 2
fi

output=$1
scripts=$(cd "$(dirname "$0")" && pwd)
host=$(rustc -vV | awk '/^host: / { print $2 }')
read -r version url digest < <(python3 - "$scripts/../dependencies.json" "$host" <<'PY'
import json
import sys

with open(sys.argv[1]) as manifest:
    lock = json.load(manifest)
archive = lock["targets"][sys.argv[2]]["archives"]["codex"]
print(lock["versions"]["codex"], archive["url"], archive["sha256"])
PY
)
temporary=$(mktemp -d)
trap 'rm -rf "$temporary"' EXIT
codex=${RIFT_CODEX_PATH:-codex}
if [[ -z ${RIFT_CODEX_PATH:-} && $("$codex" --version 2>/dev/null || true) != "codex-cli $version" ]]; then
    bash "$scripts/install-dependency.sh" "$url" "$digest" "$temporary/codex.tar.gz"
    tar -xzf "$temporary/codex.tar.gz" -C "$temporary"
    codex="$temporary/bin/codex"
fi
if [[ $("$codex" --version) != "codex-cli $version" ]]; then
    echo "Schema generation requires Codex CLI $version" >&2
    exit 1
fi
mkdir -p "$output/v1" "$output/v2"
mkdir "$temporary/home"
CODEX_HOME="$temporary/home" "$codex" app-server generate-json-schema --experimental --out "$temporary/schema"
for schema in JSONRPCRequest JSONRPCResponse JSONRPCNotification JSONRPCError; do
    cp "$temporary/schema/$schema.json" "$output/"
done
for schema in InitializeParams InitializeResponse; do
    cp "$temporary/schema/v1/$schema.json" "$output/v1/"
done
for schema in ThreadStartParams ThreadStartResponse \
    ThreadGoalSetParams ThreadGoalSetResponse ThreadGoalUpdatedNotification \
    TurnStartParams TurnStartResponse TurnSteerParams TurnSteerResponse TurnInterruptParams \
    TurnInterruptResponse TurnStartedNotification TurnCompletedNotification ThreadTokenUsageUpdatedNotification \
    ItemStartedNotification ItemCompletedNotification AgentMessageDeltaNotification \
    CommandExecutionOutputDeltaNotification ErrorNotification CommandExecParams CommandExecResponse \
    ModelListParams ModelListResponse ExperimentalFeatureListParams ExperimentalFeatureListResponse; do
    cp "$temporary/schema/v2/$schema.json" "$output/v2/"
done
