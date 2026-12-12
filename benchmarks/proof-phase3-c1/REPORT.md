# Phase 3-C1 · 原模型精确可行见证

该阶段从已经验收的 Phase 3-A 工作区开始。基线保留了代码、配置、工具链、已验证二进制与原模型和目标哈希。使用 Lean 4.24.0、固定 Mathlib、GMP 导出和独立 Bubblewrap 内核流程。[基线快照](runs/phase3-a-baseline/) · [历史输入复现](INPUTS.md)

## 通用证书与数学结论

证书 JSON 绑定 `task_id`、冻结原模型 BLAKE3 和原目标 BLAKE3，另外提供按全部原列顺序排列的有理数赋值和精确的归一化目标。数字为整数或有理字符串，分母正且有大小限制。Rust 核对归档任务与原模型，重新生成并核对原 Claim 目标，将受控数据和来源确定性写入 Lean 环境。证明结论由独立 Lean 检查产生。

Lean 检查赋值维度、原列的双侧有限界、整数列是否取整数、每个矩阵索引、全部原始行的两侧界，以及从完整目标支撑、偏移和方向重算的目标是否等于声明值。分块定理将各个布尔检查精确组合回同一个完整模型。大而稀疏的赋值使用按原列索引排序的非零值树和精确位图。Lean 检查树索引、范围、非零值与位图一致，缺省值为精确零。位图为零的坐标可以跳过乘加，Lean 证明其结果与完整有理点积相同。健全性定理证明存在原模型的可行赋值及其精确目标，严格小于原下界时返回 `disproved`。等值及较大值可在独立 `--feasible-only` 实验中返回 `feasible`。

冻结历史模型的标准 Lean 部分和证书验证使用的派生目标分别归档和单独哈希。对于大输入，从相同核对过的 GMP 导出构造完整分块常量。受保护的有限数值由确定性解析器生成 typed Lean 数据。独立内核保留 Wire V2 依赖重检和原有三个公理。C1 的自由 Lean 候选仍可提交。Agent 也可自主选择提交精确 witness 文件，由同一验证器检查。没有扩展精确最优性终止或运行时政策。[C1 Lean 健全性](../../proof-lean/RIFTProof/Witness.lean) · [分块模型](../../crates/rift/src/proof/compact.rs) · [证书入口](../../crates/rift/src/proof/witness.rs)

## 确定性验收

固定 Lean 的 [WitnessTests](WitnessTests.lean) 验证有理数、有限上下界、整数性、原始行、索引和维度、最大化和偏移、分块边界及三种目标和界的比较。常规 CLI 小模型实验另外执行 13 个对照并全部符合预期，包含 1 个正式证伪、1 个精确可行、5 个 Lean 拒绝、5 个证书输入拒绝和 1 个原模型文件缺失。三次准备另行记录。[CLI 机读结果](runs/c1-small/results.jsonl) · [工作区及旧闭环回归日志](runs/regression/)

固定哈希版本重跑 Phase 2 的九个小模型及三个异常输入探针，共 30/30 匹配，包含 18 个有效界、9 个错误界和 3 个预期输入拒绝。工作区全功能回归 84 项、独立内核回归 3 项、Mock Strict 1 项，均通过。新增 2051 列密集行对照的有效见证在 31.077 秒得到正式证伪，违反同一行的见证被 Lean 拒绝。[Phase 2 机读结果](runs/regression-named/phase2.jsonl) · [工作区与内核日志](runs/regression-named/) · [密集行正反对照](runs/c1-packed-final/results.jsonl)

## leo2 Claim 310

原 Claim 的归一化界为 404655210。独立历史重建通过匿名列映射得到覆盖 11,100 列、593 行的精确赋值，其中 27 项非零。历史 Python 复核的精确目标为 `10101936028/25`（404077441.12），比 Claim 低 577768.88。证书为 100,189 字节，原模型 BLAKE3 为 `3ee38ec5256a59e32236dd7fb7ee5ffc857a41918276bd29710e33a5ce94998c`，历史目标 BLAKE3 为 `5e1977f9fca3f2620df27597e0af5ff38f805ed115e985b479d8bfd4abd4073f`。Python 复核用于提取及交叉检查，始终与 Lean 判定分开记录。

| E1 离线开发对照 | 观测 |
| --- | --- |
| 旧式平面 Lean 数据 | 4.70 MB 实例源码，约 299 秒仍在目标编译，未进入证书检查 |
| Typed 数据宏，单独一整个编译单元 | 1.84 MB 实例源码；先遭遇 Lean 栈限制，分配固定 64 MiB Lean 线程栈后遇到已有 32 MiB 单文件上限 |
| Typed 数据宏，分为完整 17 个数据模块 | 17 个模块均完成编译，仍使用原单文件大小限制。300 秒对照在证书展开阶段时限停止 |
| 同一稠密赋值路径，离线成本诊断 | 任务约 596.061 秒，候选 elaboration 执行 425.350 秒后触及 2,000,000 heartbeats，未进入独立复核 |
| 位图稀疏赋值，初版分块证明 | 任务 301.995 秒，elaboration 141.376 秒后报告嵌套证明递归深度和 256 个候选声明依赖上限，未进入独立复核 |
| 稀疏零值直跳与逐步组合 | 任务 300.961 秒。elaboration 暴露列合并的递归深度和目标检查的 `rfl` 归约问题，未进入独立复核 |
| 显式列起点与分组，展开行列尾部 | 任务 305.045 秒。块检查与组合通过后，Wire V2 序列化触及 32 MiB 文件限额，elaboration 进程以 `SIGXFSZ` 结束。 |
| 具名尾部，行列检查共用局部上下文 | 任务 343.445 秒。仍在列块组合时遇到 elaboration 递归深度限制。 |
| 隔离局部上下文，列宽仍用 `rfl` | 任务 395.929 秒。elaboration 在列宽归约触及递归深度，独立回放未启动。[机读结果](runs/e1-scoped/witness-result.json) |

在同一冻结 leo2 的分块探针中，最大一行有 11,100 项，仅用稀疏树时约 17.479 秒，用位图辅助为 7.544 秒，位图零值直接跳过算术为 6.220 秒。对相同 167 个行块的拼接做隔离测量，展开尾部的证明值序列化为 28,737,510 字节，引用具名尾部时为 379,404 字节。该隔离探针以每块检查为参数，测量拼接证明的编码开销。实现把行列后缀定义写入受保护目标，证明逐块引用它们。具体数据和各块检查仍由同一 Lean 语义约束，Wire V2 和原有资源限额继续生效。[平面对照](runs/e1-initial/witness-result.json) · [单文件对照](runs/e1-packed-final/witness-result.json) · [分模块 300 秒对照](runs/e1-shared/witness-result.json) · [稠密离线成本](runs/e1-offline-cost/witness-result.json) · [首轮完整稀疏试验](runs/e1-sparse-full/witness-result.json) · [逐步组合结果](runs/e1-final/witness-result.json) · [发包超限结果](runs/e1-structured/witness-result.json) · [行拼接探针](runs/sparse-probes/structured-rows/probe.log)

在隔离行列上下文后，2051 列控制例进一步定位到列宽等式的 elaborator `rfl` 归约。最终实现把列宽等式与列域检查放在同一内核判定组内。生成的分块候选局部使用 `maxRecDepth 2048`，覆盖数据组合所需的归约深度。字节、依赖数、heartbeat 和独立回放规则沿用原限额。[具名尾部旧结果](runs/e1-named/witness-result.json) · [列宽修复前的控制例](runs/c1-packed-regression/results.jsonl)

### E1 完整冻结模型认证

最终 E1 返回 **`disproved`**。独立 Lean 内核检查 11,100 列、593 行和 219,959 个矩阵非零元，认证精确可行值 `10101936028/25`，并验证该值严格低于 Claim 310 的 404655210。100,189 字节的见证 BLAKE3 为 `4ceeb9f4e65b8fa1bb496639b7055745dd63edc33e6d6adcaf0c3f5e85ed4c9b`，派生证书目标 BLAKE3 为 `3ab2534913a0806bb3fc78c37ceeaeec21f1a2972f643c3962b6f2735b3fc547`。原模型和原 Claim 目标由其各自历史摘要另行绑定。包含原始赋值的 Wire V2 包保存在本地。[认证结果](runs/e1-checked-length/witness-result.json) · [独立内核回执](runs/e1-checked-length/kernel-receipt.json)

| E1 指标 | 实测 |
| --- | ---: |
| 生成原模型与原目标 | 2.363 秒 |
| 生成分块 Lean 表示 | 0.238 秒 |
| 17 个共享模块编译 | 147.393 秒 |
| 17 模块源码及编译产物 | 1,811,167 字节源码，241,686,536 字节 `.olean` |
| 证书目标编译 | 2.817 秒 |
| Lean 候选 elaboration | 117.661 秒 |
| 独立内核回放 | 119.257 秒 |
| Rust 任务总墙钟 | 394.102 秒 |
| GNU time 进程统计 | 381.87 秒，峰值 RSS 693,188 KiB |
| Wire V2 证明包 | 9,558,605 字节，192 项传递依赖 |

构建 RIFT 并准备冻结输入后，可使用独立的 `--stage packed` 和 `--stage e1` 重现密集行对照和已知见证核验。E1 子命令用 720 秒离线实验预算，退出码 1 对应 `disproved`。GNU time 数据另存，分别报告进程外层计时和应用内计时。[复现命令](INPUTS.md) · [原始计时](runs/e1-checked-length.time)

### 真实 Agent

E2 的工作区加入已知证书，让真实 Agent 选择提交格式。E3 只挂载原始归档可恢复的 Adaptive 文件、投影 transcript、supporting evidence 和受保护任务材料。实验的原 Claim、模型和目标绑定一致，E3 工作区独立于 E2。

| 真实复测 | Agent 行为及结论 |
| --- | --- |
| E2 首次，任务预算 420 秒 | Agent 选择 `Witness.json`，已提交 100,189 字节的文件，与已知证书字节完全一致。真实回合已结束。外层 480 秒时限前仅归档了候选。复测版本重用这条任务已经从冻结模型导出的类型化数据，移除了提交后对 6.5 MB JSON 的无缓冲重复读取。 |
| E2 第二次，任务预算 900 秒 | 再次选择并提交已知见证，生成 195.728 秒。进入正式证书检查后遇到同一列块组合递归深度和目标归约问题，任务于 459.736 秒输出 `unknown`。该轮的标准构建路径在执行测试时被另一构建更新，运行器据此标记了路径摘要变化。 |
| E2 第三次，任务预算 900 秒 | 固定版本再次提交同一见证。生成 209.989 秒、复核流程 165.762 秒、总任务 586.506 秒。触及与同版本 E1 相同的 Wire V2 文件上限，任务输出 `unknown`。 |
| E2 第四次，任务预算 900 秒 | 固定版本提交已知见证，生成 244.140 秒、复核流程 128.603 秒、总任务 556.383 秒。失败阶段与同版本 E1 的列宽归约一致。[机读结果和会话](runs/c1-live-e2-scoped/) |
| E2 最终复测，任务预算 900 秒 | Agent 选择证书工具，按原任务提交与已知见证逐字节一致的文件。该任务独立回放得到 **`disproved`**。生成 261.284 秒，共享模块编译 108.498 秒，复核流程 207.563 秒，总任务 585.575 秒。 |
| E3，任务预算 420 秒 | Agent 阅读真实历史材料并用 Lean 程序尝试搜索和修复赋值。415.715 秒的生成阶段结束时未提交候选，任务输出 `unknown`，验证用时为 0。最后的探索状态仍处于反例搜索与可行性修复。 |

这几个实验均为服务选中的 `gpt-6.2-sol` high。E2 首轮最后一次累计 token 事件为 951,101（输出 5,975），第二轮为 865,490（输出 5,831），E3 为 1,918,689（输出 14,053）。这些值包括多轮累计输入及缓存读取。E3 搜索和 E2 复测共用一个冻结 MIP 实例。公开记录保留 E2 的判定和时序，以及 E3 的完整会话事件，机器路径已统一处理。[首轮机读结果](runs/c1-live/results.jsonl) · [E2 第二次机读结果](runs/c1-live-e2-final/results.jsonl) · [E2 第三次机读结果](runs/c1-live-e2-structured/results.jsonl) · [E3 任务结果](runs/c1-live/e3/proof-archive/tasks/d7c21ac4-e495-4b77-a9da-15ac9537bc6a/result.json)

最终 E2 与 E1 使用同一二进制和固定的 Lean 项目。RIFT 在 E2 任务内从原模型重新准备受保护的数据，并独立导出了与 E1 相同的 9,558,605 字节证明包。Lean 目标编译 2.342 秒，候选 elaboration 104.665 秒，fresh kernel 回放 100.542 秒。最终 token 事件累计 1,287,653 token（输入 1,280,714，缓存输入 1,185,536，输出 6,939）。GNU time 记录峰值 RSS 1,619,956 KiB。该尝试确认了 Agent 使用给定见证完成认证的能力，自主搜索能力由 E3 单独观测。[最终 E2 实际命令](runs/c1-live-e2-checked-length/e2/command.json) · [机读结果](runs/c1-live-e2-checked-length/results.jsonl) · [内核回执](runs/c1-live-e2-checked-length/e2/proof-archive/tasks/d7c21ac4-e495-4b77-a9da-15ac9537bc6a/kernel-receipt.json) · [公开实验归档说明](../PROOF-EXPERIMENT-ARCHIVE.md)

## 后续研究依据

当前完整见证的冷模型编译、候选 elaboration 和独立回放各占较大时间；后续比较同一冻结模型的可信编译复用和核内计算成本，可以定位真实收益。E3 的失败发生在证书提交之前。可用独立的搜索对照测试更结构化的历史证据如何影响准确赋值的发现，并继续用同一内核检查作最终判定。rmatr200-p5 的先行工作可从有限覆盖的独立小型例子开始，分别测量规约、覆盖与执行证书是否可组合。[计算型证明调查](../../docs/computational-proof-rmatr200-p5.md)

## 补充归档

E3 公开转录保持原运行的 433 条事件，另附 Agent 写出的搜索程序和中间状态。E1 和最终 E2 的生成 Proof term 和 Wire V2 证明包分别逐字节一致，因此各归档一份。Proof term 与 Wire 引用需要从各自实验输入生成的受保护模型和见证定义。[E3 Proof transcript](runs/c1-live/e3/proof-archive/transcript.jsonl) · [E3 搜索产物](runs/c1-live/e3/proof-archive/work/d7c21ac4-e495-4b77-a9da-15ac9537bc6a/) · [见证组合证明](runs/e1-checked-length/WitnessProof.lean) · [Wire V2 包](runs/e1-checked-length/proof-wire-v2.json.gz)
