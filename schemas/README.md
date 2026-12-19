# RIFT v0.5 schemas

The [report header](report-v3.json) and [result](result-v3.json) use version 3.
A report starts with a four-byte big-endian JSON length, followed by the header
and exactly the declared number of artifact bytes.

- A candidate uses MIPLIB SOL. Start with `=obj=` and the objective, then write one variable and value per line. Omitted assignments are zero.
- Dual bounds, infeasibility and unboundedness require a nonempty evidence file.
- `model_bind` sends `module`, `declaration` and `source_bytes`. The artifact is UTF-8 JSON Lines with one `[module_name, source]` per line. The immediate response gives a `binding_revision` when queued. Read `binding` from `status` for the latest outcome. The revision, content hash and declaration refer to the submitted snapshot.
- `proof_finish` has no artifact. It stops the run immediately. `proof_finished_ms` records receipt time. An `optimal` result with `agent_reported` trust may still have a nonzero or unknown gap. Check `termination`, the actual bounds and the binding status separately.

The release also contains the Codex App Server protocol schemas used by RIFT.
Regenerate them with `bash scripts/generate-codex-schemas.sh schemas/codex`
and the pinned Codex CLI 0.172.0. The upstream attribution is included at
`third-party-licenses/Codex-NOTICE.txt`.
