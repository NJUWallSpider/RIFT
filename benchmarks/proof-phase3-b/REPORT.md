# Phase 3-B · gfd 完整模型下界认证

本阶段使用历史 `gfd-schedulen180f7d50m30k18` Claim 13，原匿名冻结模型 BLAKE3 为 `3e32d88e602c5196baff8f753a65f520695d8bec9157a12cebb52f671dcf8287`。模型有 227,535 列、457,985 行、1,233,372 个非零矩阵项。完整原始目标的 BLAKE3 为 `d22aa7422e30bc9a054dca7e88fa1ebe9feb14a9eaf8803f036fd9add0bdff41`。原始历史上下文保留归档中实际可恢复的 workspace、Claim supporting evidence 和 transcript 投影。[基线和来源](BASELINE.md) · [输入重建](../proof-phase3-c1/INPUTS.md)

## 完整模型与切片

精确导出器仍从冻结 MPS 生成有理数模型。新版把原行列顺序及数据保存到受保护共享 Lean 模块，行列保留全部有限界、整数性及稀疏系数。数字由原始规范有理字符串编码，直接构成 Lean 中的精确数据。目标系数、方向和偏移与完整模型共用同一数据。共享模型的冷编译使用当前 verifier 的 Lean、嵌入式模块和固定 Mathlib，产物只在该 verifier 的私有目录中建立与只读使用。热缓存核对模块名及源代码 BLAKE3，同名异内容拒绝复用。任务归档里的旧 `.olean` 可用来诊断，新的验签从被冻结模型重新生成可信源。

当前实现覆盖目标只含一个非零项的模型。该任务保留原索引 188053（从 0 开始）的 `X00203803` 列区间，并保留完整目标支撑、方向及偏移。Lean 先证明受保护模型在该原位置的列是切片所指列，再从完整可行性推出切片可行性，并检查目标逐点相等。对 Claim 13，完整规范化目标为该变量值，该变量下界为 1。切片证明通过 `ColumnSlice.lifts` 提升，独立进程最终检查的仍是 `Rift.Target.model.ValidLowerBound Rift.Target.bound`。实验没有声明 1 可达到或满足精确最优性。

Agent 可读的结构化摘要包括维度、原始目标支撑、系数、方向、偏移及被保留列的精确上下界。该摘要用于查找证明思路。所有采信依赖 Lean 从受保护的完整模型推导。当前单列路径未实现任意行列的通用查询接口。[切片定理](../../proof-lean/RIFTProof/Slice.lean) · [编码及定位](../../proof-lean/RIFTProof/PackedModel.lean) · [共享模型和目标生成](../../crates/rift/src/proof/gfd.rs) · [独立加载与验证](../../crates/rift/src/proof/verifier.rs)

## 已完成的确定性实验

| 指标 | 原完整目标基线 | 共享模型及 Claim 分离 |
| --- | --- | --- |
| 精确模型 JSON | 100,070,007 字节 | 继续复用同一完整精确数据 |
| 完整 Lean 模型源码 | 64,154,052 字节的原目标文件含模型 | 15,898,541 字节的独立共享模块 |
| 单条 Claim 源码 | 同一个完整文件 | 986 字节，含共享模型源的 BLAKE3 |
| 保存的查询摘要 | 无 | 356 字节的序列化摘要 |
| 冷模型准备 | 30.00 秒 | 25.078 秒，含冻结模型和原目标绑定核对 |
| 共享模型编译 | 同下方冷编译 | 8.042 秒，生成 18,417,904 字节 `.olean` |
| Claim 冷编译 | 86.59 秒时超时，未输出 `.olean` | 1.470 秒，生成 46,960 字节 `.olean` |
| 同进程、另一条 Claim | 无 | 模型缓存命中 6 毫秒，Claim 1.416 秒。暖探针只编译了界 0 |

对原 Claim 13 提供单独存档的确定性 Lean 候选，独立核验返回 `verified`。新任务墙钟 36.654 秒。复核流程 7.295 秒，其中 Claim 编译 1.395 秒、elaboration 1.523 秒、独立回放进程 4.374 秒。此任务无 Agent 生成耗时。基线冷编译尝试结束时仍未进入核验，因此原完整模型的认证成本只有已观测的阶段下界。这里的进程复用只发生于同一 verifier 和同一精确模型，新的 CLI 进程会重新准备共享模型。[冷暖实验](runs/compact-cold-warm/result.json) · [确定性证明](claim13.lean) · [完整模型最终判定](runs/gfd-deterministic/result.json)

## 真实 Agent 与原样候选复验

使用实际可恢复的历史 workspace、Adaptive transcript 投影与 Claim 13 证据。真实 Codex 会话由服务选择 `gpt-6.2-sol`，推理强度为 high。210 秒任务内，模型准备花了 26.713 秒，共享模型编译花了 7.734 秒，Agent 回合运行 172.757 秒。Agent 写出一个 268 字节的候选，回合在本地 Lean 自检尚未返回时耗尽预算。任务留下 `unknown / generation_timeout`，未进入独立核验。最后一条可用 token 事件记录累计 251,906 token，其中输入 250,108（缓存 197,504），输出 1,798。[真实回放结果](runs/gfd-replay/result.json) · [真实会话 transcript](runs/gfd-replay/transcript.jsonl) · [原样候选](runs/gfd-replay/work/0744ad93-9070-420a-b9c8-834be73efd8f/Candidate.lean)

用该候选的原始字节启动一次独立复验，得到同一冻结原模型及 Claim 的 `verified`。本次使用 50.529 秒，其中准备 30.809 秒、共享模型编译 9.673 秒、复核流程 9.441 秒。复核流程内，目标编译 1.757 秒、候选 elaboration 1.956 秒、独立内核回放 5.726 秒。候选 BLAKE3 为 `30181be587ca7a7aa901d42ac1e4aea2765c4002d95a92d84c5edb90ee1524ae`。该结果建立了真实 Agent 自行生成的数学证明有效，也保留了首次实时回放未完成的判定。两次运行只涉及一个独立 MIP 实例。[复验结果](runs/gfd-replay-fixed-candidate/result.json) · [Wire V2 包与内核回执](runs/gfd-replay-fixed-candidate/tasks/0744ad93-9070-420a-b9c8-834be73efd8f/)

## 复现

按照历史输入说明生成本地 `gfd-task-baseline.json`。以下示例使用当前构建的 RIFT 及项目固定的 Lean 工具链。[历史输入准备](../proof-phase3-c1/INPUTS.md) · [公开实验归档](../PROOF-EXPERIMENT-ARCHIVE.md)

```sh
rift_bin="${CARGO_TARGET_DIR:-target}/debug/rift"
task=benchmarks/proof-phase3-b/runs/repro-inputs/gfd-task-baseline.json
"$rift_bin" proof --task-seconds 240 compact "$task" \
  --prepare-only --warm-bound 0 --output ./gfd-cold-warm
"$rift_bin" proof --task-seconds 240 compact "$task" \
  --candidate benchmarks/proof-phase3-b/claim13.lean --output ./gfd-fixed-proof
"$rift_bin" proof --task-seconds 210 compact "$task" --output ./gfd-agent-replay
"$rift_bin" proof --task-seconds 210 compact "$task" \
  --candidate benchmarks/proof-phase3-b/runs/gfd-replay/work/0744ad93-9070-420a-b9c8-834be73efd8f/Candidate.lean \
  --output ./gfd-agent-candidate-recheck
```

输出路径应是新建的持久目录。阶段结果、模型与目标绑定、候选和独立判定按运行目录核查。每次需要完整模型时，在本地由冻结输入重新生成。
