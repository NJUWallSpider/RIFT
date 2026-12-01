# RIFT v0.1 schemas

The report header and result files use schema version 2. Candidate solutions use
MIPLIB SOL. The first line contains `=obj=` and the reported objective, followed
by one variable and value per line. Omitted assignments are zero. Report
headers use a four-byte big-endian JSON length followed by the JSON and the
announced raw artifact bytes. The controller determines mathematical acceptance.

The release also contains the Codex App Server protocol schemas used by RIFT.
Regenerate them with `bash scripts/generate-codex-schemas.sh schemas/codex`
and the pinned Codex CLI 0.172.0.
