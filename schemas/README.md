# RIFT v0.2 schemas

Use [report-v3.json](report-v3.json) for the protocol header and [result-v3.json](result-v3.json) for the terminal result. The v2 schemas are retained for historical files. Do not upgrade a v2 `agent_reported` decision to v3 by relabeling it.

Each request starts with a four-byte big-endian header length and a UTF-8 JSON header of at most 64 KiB. The declared raw payload follows. Submit a MIPLIB SOL starting with `=obj=` and the reported objective, then one variable and value per line. Omitted variables are zero. A bound uses the original decimal text. Evidence, methods and solutions are read by the client. A proof snapshot consists of a sequence of entries with a two-byte name length, eight-byte size, UTF-8 relative name and exact bytes. Lengths are big-endian and the snapshot has a BLAKE3 digest. The session endpoint governs authorization.

The release includes Codex App Server schemas. Regenerate them with `bash scripts/generate-codex-schemas.sh schemas/codex` and the pinned Codex CLI 0.172.0. The release includes attribution under `third-party-licenses/Codex-NOTICE.txt`.
