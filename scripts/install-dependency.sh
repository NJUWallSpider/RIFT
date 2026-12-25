#!/usr/bin/env bash
set -euo pipefail

url=$1
expected=$2
output=$3
headers=()

# The public Homebrew container registry issues an anonymous pull token.
case "$url" in
    https://ghcr.io/v2/*/blobs/sha256:*)
        repository=${url#https://ghcr.io/v2/}
        repository=${repository%%/blobs/*}
        token=$(curl -q -fsS --retry 3 --connect-timeout 15 --max-time 60 \
            --proto '=https' --get --data-urlencode "scope=repository:$repository:pull" \
            --data-urlencode 'service=ghcr.io' https://ghcr.io/token |
            sed -n 's/.*"token"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
        test -n "$token"
        headers=(-H "Authorization: Bearer $token")
        ;;
esac

progress=(--silent)
if [[ -t 2 && ${RIFT_HIDE_PROGRESS:-0} != 1 ]]; then
    progress=(--progress-bar)
fi
# A dropped connection can leave a partial archive (curl 18). Let curl
# restart the staged file, then verify the completed bytes before extraction.
curl -q -fSL "${progress[@]}" --retry 3 --retry-all-errors --connect-timeout 15 --max-time 600 \
    --proto '=https' --proto-redir '=https' ${headers[@]+"${headers[@]}"} --output "$output" "$url"
if command -v sha256sum >/dev/null 2>&1; then
    digest=$(sha256sum < "$output")
else
    digest=$(shasum -a 256 < "$output")
fi
if [[ ${digest%% *} != "$expected" ]]; then
    printf 'SHA-256 mismatch for %s\n' "$url" >&2
    exit 1
fi
