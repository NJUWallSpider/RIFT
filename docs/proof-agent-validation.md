# RIFT Proof Agent MVP 验收记录

记录日期为 2026 年 12 月 11 日，时区为 Asia/Shanghai。本页记录实际构建、算例、结果和可核查的证据。安装与复现命令见 [操作手册](proof-agent.md)。

Phase 2 的复现入口、统一结果和后续实验记录见 [Phase 2 基准目录](../benchmarks/proof-phase2/README.md)。

Phase 3 的独立 Lean 验证器改动与复测见 [Workstream A 报告](../benchmarks/proof-phase3-a/REPORT.md)。

## 闭环验收结论

**图中的五步闭环已在 `examples/first.mps` 上以真实 Strict 运行完成。** Adaptive 提交有限下界 4，Controller 自动生成 Lean 目标，独立的 Codex Proof Agent 自主写出证明，独立 Lean 验证返回 `verified`，Controller 正式采信 Claim 12 并以 `lean_verified` 信任级别纳入界聚合。真实求解涉及 **1 个不同的 MIP 实例**。独立生成、历史 Claim 回放和归档复验均复用了该实例。

最终求解状态为 `optimal`，上下界均为 4。终止由数值规则触发，使用 Adaptive 提交并经 MIPLIB Checker 校验的可行解（Claim 9）和 HiGHS 给出的同值下界（Claim 26），`termination.trust` 为 `solver_reported`。Claim 12 的形式化结论覆盖原始 MPS 的全局下界 4。

### 五个节点与原始证据

以下秒数均相对于该次求解开始。实例 `FIRST` 最小化 `X + 2Y`，约束为 `X + Y ≥ 3`、`0 ≤ X ≤ 2`、`Y ∈ {0,1}`，其中 `X` 为整数。

| 验收节点 | 观测结果 | 可核查记录 |
| --- | --- | --- |
| 1. Adaptive 提交正确的 dual bound | 52.052 秒，提交下界 4 和 `bound-4.txt`。回执为 `proof_status: pending`、`accepted: false`。 | `events.jsonl` 事件 12。`adaptive/transcript.jsonl` 第 72 行记录报告命令与回执。 |
| 2. Controller 自动生成 Lean 目标 | 事件 12 同步产生 `create_proof_task`。Proof Agent 启动前已归档 `exact-model.json`、`task.json` 和 `RIFTTarget.lean`。Lean 目标是 `model.ValidLowerBound 4`。 | 事件 12 的任务绑定与任务归档。目标生成没有单独的计时事件。 |
| 3. 独立 Proof Agent 自主完成证明 | 52.704 秒启动 Proof Agent，134.731 秒归档 `Candidate.lean`。Agent 读取目标、Adaptive 证据和 transcript，使用变量上界及需求约束推出 `X = 2`、`Y = 1`，验证目标值为 4。 | 事件 14 和 24。`proof/transcript.jsonl` 第 64、66、68、87、94、98 行记录相关读取、本地检查与候选写入。 |
| 4. Lean 独立验证通过 | 143.196 秒收到 `verified`，记录的独立验证耗时为 8.462 秒。 | 事件 25 的 `result` 和任务 `result.json`，含目标与证明哈希。 |
| 5. Controller 正式采信 | 事件 25 同时应用 `proof_status_changed: verified` 与 `claim_changed: accepted`。Strict 对这个通过验证的 Claim 赋予 `lean_verified`。同值 HiGHS 下界于 145.043 秒到达，随后事件 27 提交终止。 | 事件 25–27、最终 `result.json` 和 [Strict 采信逻辑](../crates/rift-core/src/controller/proof.rs)。 |

真实运行参数为 `strict`、2 线程、195 秒求解上限、125 秒单任务上限，关闭 TUI 和 Observer，输出 JSON。验收外层脚本将原生 HiGHS 的启动延后 145 秒，以便简单算例容纳两次真实 Codex 会话。145.043 秒包含这段人为等待。原版 HiGHS 解同一模型的数值终止时间为 0.056 秒。

## 构建与工程测试

| 项目 | 实际结果 |
| --- | --- |
| 环境与源码 | Ubuntu 24.04 / WSL 2，Rust 1.96.0，Codex CLI 0.172.0。原版基线提交为 `99e79ed57855327729509932eeb787aaae4cf09e`。MVP 在以此提交为基线的工作区中构建。 |
| 原版构建与回归 | 原版工作区测试 49 项通过。补齐已安装的 `uv` 到 PATH 后，原版 mock runtime 测试 18 项通过。原生 HiGHS 示例返回 `optimal`，上下界均为 4。 |
| MVP Rust 构建与回归 | `cargo build --workspace --locked --offline`、`cargo clippy --workspace --all-features --locked --offline --all-targets -- -D warnings` 和 `cargo test --workspace --all-features --locked --offline` 均通过。工作区测试通过 80 项，依赖真实 Lean 或 Codex 沙箱的用例另行执行。 |
| Lean 构建与预检 | Lean 4.24.0，Mathlib 固定在 `f897ebcf72cd16f89ab4577d0c826cd14afaafc7`。`lake build` 报告 802 项任务完成。`rift proof check` 通过。 |
| 独立验证器与权限 | 独立验证器测试通过，覆盖合法界、可行反例、目标不匹配、未经授权的公理、伪造展开产物和超时。真实 Codex / Bubblewrap 探测通过。Proof 可以读 Adaptive 文件并在自身工作区编译 Lean。Adaptive 直接读取、写入 Proof 文件及经符号链接访问的尝试均被拒绝。 |
| Controller 回归 | Strict 和 Shadow、最大化的方向归一化、重复或错配结果、撤回、任务迟到、全局期限、两车道退出以及数值 Baseline 独立终止均通过自动化测试。 |

已构建的功能包括 GMP 精确模型导出、确定性的 Lean 目标生成、异步 Proof 队列、`off` / `shadow` / `strict` 策略、独立验证与证明归档，以及独立任务生成、历史回放和归档复验命令。Strict 的证明范围为 Adaptive 有限 dual bound。仅有容差可行 incumbent 与精确下界时，精确 gap 为 `unknown`。

## 实际算例与效果

| 路径 | 模型和任务 | 观测结果 |
| --- | --- | --- |
| 原版原生求解 | `examples/first.mps`，HiGHS | `optimal`，上下界皆为 4。会话 `3c908cc4-f5fa-41bb-b7bf-52049c47206d`。 |
| 真实 Strict 闭环 | 同一 MIP，真实 Adaptive 和真实 Proof Agent，Claim 12 | 证明下界 4，Lean 验证 8.462 秒，Controller 正式采信，原生 HiGHS 随后支持 `optimal` 终止。 |
| 独立真实生成 | 同一 MIP，下界 4，人工提供输入证据，真实 Proof Agent 生成证明 | `verified`，Lean 验证 8.586 秒。 |
| 历史真实回放 | 同一真实运行的 Claim 12，重新启动 Proof Agent | `verified`，Lean 验证 8.123 秒。目标哈希与原任务一致，重新生成的候选证明哈希不同。 |
| 归档复验和完整性检查 | 复验 Claim 12 的原始候选，再用修改过目标哈希的任务复验 | 原始候选 `verified`，Lean 验证 8.383 秒。修改目标哈希的任务返回 `error`，退出码 2。 |
| Mock Strict 集成 | 一变量 LP，最小化 `x`，且 `x ≥ 4`。Mock Adaptive 报下界 3，Mock Worker 报下界 0，使用真实 Lean 验证 | Adaptive 先退出，Controller 等待验证并采信下界 3。最终 `dual_trust: lean_verified`、`status: exhausted`。 |
| 独立 Lean 小模型判定 | 一变量整数模型，最小化 `x`，且 `x ≥ 4` | 下界 3 和 4 分别得到 `verified`，下界 5 得到 `disproved`，可行反例为 `x = 4`。 |
| GMP 导出与生成目标检查 | `FIRST` 的下界 3、4、5，以及带目标偏移的最大化模型 `max(2x + 1/2)`，`0 ≤ x ≤ 1` | 固定版本的 Lean 检查通过。`FIRST` 的下界 3 和 4 有成立证明，下界 5 有可行反例 `(2,1)`。最大化检查覆盖上界 `5/2` 对应的归一化下界 `-5/2`。 |

真实算例记录限于小型 `FIRST` 模型。在该模型中，变量上界和需求约束已足以证明结论。当前记录没有不同真实实例上的闭环结果、复杂整数证明或大规模运行数据。

## 归档索引

以下路径均位于 Ubuntu WSL。审计时可用 `events.jsonl` 将提交、任务、验证和采信关联起来，用 `proof/transcript.jsonl` 查看真实工具调用，用任务目录查看 Lean 源码与验证结果。

- 真实 Strict 会话目录为 `~/.local/share/rift/runs/c37b9e92-0eed-4830-b24d-20d831b02568/`。
- Claim 12 的任务目录为会话下的 `proof/tasks/c37b9e92-0eed-4830-b24d-20d831b02564/`。其中有 `request.json`、`task.json`、`exact-model.json`、`RIFTTarget.lean`、`Candidate.lean` 和 `result.json`。
- 独立生成和真实回放的验收归档分别位于 `/tmp/rift-proof-mvp-validation/real-standalone/` 和 `/tmp/rift-proof-mvp-validation/real-replay/`。

| 真实 Strict 任务的归档字段 | 值 |
| --- | --- |
| 原始 MPS 哈希 | `73df64cf95f85cf48e5ac3c55f66f1216d93e621e284db8d9394a2d6fc3a3558` |
| Adaptive 证据哈希 | `4c42154513308b908e0892c9c5ee5b8d2e50b81334f7f885c2904871fe85332a` |
| Lean 目标哈希 | `9dad7ffbc5d3738d049160d006c92e8c5519b8e9ff3a3bf9388f85b81b09a29a` |
| 原候选证明哈希 | `df91c264dea8c56b916919ebf2b7f0f7452b43e6dbd7b652886c6ef301e56a67` |
