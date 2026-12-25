# RIFT verification feedback

```json
{{feedback_json}}
```

Use the latest `rift status --json` output. Discard withdrawn claims and obsolete goals. You can continue proving during binding. Before submitting, confirm that `binding.status` is `passed` for the current revision of the original model. If Replay rejects the proof, use `proof.last_error` to correct it and resubmit.
