# Proof Agent 实验归档

本目录保存 Proof Agent 实验的发布副本。运行记录保持原 `runs/` 路径。报告中的判定、计时、任务标识、内核回执和摘要沿用实际运行结果。部分结构化日志重新排版，机器本地路径使用 `<workspace>`、`<experiment-toolchain>`、`<home>` 或 `<temporary-directory>` 代替。涉及本地输入的错误详情只保留故障类别。发布副本的 SHA-256 和字节数见 [归档清单](proof-experiment-archive-manifest.json)。

| 实验阶段 | 随仓库发布的材料 |
| --- | --- |
| Phase 2 | 小模型实例、历史核验统计、实验程序和汇总。 [Phase 2 报告](proof-phase2/REPORT.md) |
| Phase 3-A | 固定旧候选与新候选复验、负例、依赖包探针、真实单任务实验的候选与 transcript，以及工作区和内核回归记录。 [Phase 3-A 报告](proof-phase3-a/REPORT.md) |
| Phase 3-B | gfd 冷暖构建及判定、历史 replay transcript、原样 Lean 候选、独立回放包与回执。 gfd 数据可按输入来源说明准备。 [Phase 3-B 报告](proof-phase3-b/REPORT.md) · [输入来源](proof-phase3-b/BASELINE.md) |
| Phase 3-C1 | 确定性小模型与密集行正反对照、leo2 E1 和 E2 的判定及内核回执、E3 的历史回放判定、完整事件转录和搜索产物，以及回归结果。 [Phase 3-C1 报告](proof-phase3-c1/REPORT.md) |

已知 leo2 见证由另行保存的本地研究材料准备。该材料、可恢复其赋值的证书和 E2 的完整会话保存在本地。E1 和 E2 的发布回执记录独立复核结果。随仓库提供的小模型可以重新运行同一验证路径。较大的冻结模型、重复目标、二进制、Lean 缓存和发行资料按需从各实验所列来源准备或再生。

## C1 补充归档

补充归档包含 E3 的 433 条完整会话事件，机器路径已统一处理。另附 E3 自行产生的搜索程序和中间状态，以及 E1 和最终 E2 两次运行共有的生成证明与 Wire V2 包，Wire 使用 gzip 保存。[补充清单](proof-experiment-supplement.json)
