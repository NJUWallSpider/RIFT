# Controller 更新

```json
{{feedback_json}}
```

按 `kind` 和 `detail` 处理本次变化。状态可能已更新，有疑问用 `rift status --json` 核对。

- `proof_goal_issued` 时先看构建结果。就绪后读取 `$RIFT_GOAL`。`proof_goal_invalidated` 表示旧题失效，按最新 `proof_target` 继续。
- 拒绝或冲突时，按诊断修正受影响的部分。`revoked_claim_ids` 已失效。触发声明被撤销时，证明目标仍可能有效。
