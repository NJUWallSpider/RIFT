# RIFT v0.1 schemas

The report header and result files use schema version 2. Candidate solutions use
MIPLIB SOL. The first line contains `=obj=` and the reported objective, followed
by one variable and value per line. Omitted assignments are zero. Report
headers use a four-byte big-endian JSON length followed by the JSON and the
announced raw artifact bytes. Dual-bound, infeasibility and unboundedness reports
carry a nonempty evidence file. The controller determines mathematical acceptance
and decides optimality and gap-limit termination using the active bounds.

The release also contains the Codex App Server protocol schemas used by RIFT.
Regenerate them with `bash scripts/generate-codex-schemas.sh schemas/codex`
and the pinned Codex CLI 0.172.0.
The corresponding upstream attribution is included in the release at
`third-party-licenses/Codex-NOTICE.txt`.
