#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: $0 OUTPUT_DIRECTORY" >&2
    exit 2
fi

output=$1
codex=${RIFT_CODEX_PATH:-codex}
if [[ $("$codex" --version) != 'codex-cli 0.172.0' ]]; then
    echo 'Schema generation requires Codex CLI 0.172.0' >&2
    exit 1
fi

temporary=$(mktemp -d)
trap 'rm -rf "$temporary"' EXIT
mkdir -p "$output/v1" "$output/v2"
mkdir "$temporary/home"
CODEX_HOME="$temporary/home" "$codex" app-server generate-json-schema --experimental --out "$temporary/schema"
for schema in JSONRPCRequest JSONRPCResponse JSONRPCNotification JSONRPCError; do
    cp "$temporary/schema/$schema.json" "$output/"
done
for schema in InitializeParams InitializeResponse; do
    cp "$temporary/schema/v1/$schema.json" "$output/v1/"
done
for schema in ThreadStartParams ThreadStartResponse ThreadResumeParams ThreadResumeResponse \
    TurnStartParams TurnStartResponse TurnSteerParams TurnSteerResponse TurnInterruptParams \
    TurnInterruptResponse TurnStartedNotification TurnCompletedNotification ThreadTokenUsageUpdatedNotification \
    ItemStartedNotification ItemCompletedNotification AgentMessageDeltaNotification \
    CommandExecutionOutputDeltaNotification ErrorNotification CommandExecParams CommandExecResponse \
    ModelListParams ModelListResponse ExperimentalFeatureListParams ExperimentalFeatureListResponse; do
    cp "$temporary/schema/v2/$schema.json" "$output/v2/"
done
