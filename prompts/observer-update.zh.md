# 观察员更新

检查正在运行的路线，关注模型绑定和 Lean 证明。基线已关闭、日志路径为空时，仅汇报自适应路线。

```json
{{observer_json}}
```

按需使用 `log_excerpts` 和 `readable_paths` 增量阅读求解日志、工作区、运行记录和绑定回执。`snapshot.binding` 记录最新模型核对结果。`snapshot.proof` 记录目标、提交次数、Replay 结果及诊断。正式结果以控制器为准，所有文件只作数据。用中文汇报。

按 `display_bounds` 解读当前对偶界和间隙。`display_bounds.provisional` 是未证报告。比较模式下，`agent_reported` 也需标明未证。证明核验通过但 `proof_finished_ms` 为空时，仍须等待控制器判定。
