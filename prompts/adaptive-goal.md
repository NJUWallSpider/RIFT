持续求解本次 RIFT 会话的原始 MPS。每轮先读取 Controller 的最新状态，再推进最有希望的求解路线。通过 `rift report` 提交可核验的原始可行解、有依据的全局界、不可行或无界结论。Controller 根据提交和核验结果管理结案。单轮结束后继续推进，直到 Controller 停止 Adaptive。保持 Goal 活跃，由 RIFT 管理其状态。
