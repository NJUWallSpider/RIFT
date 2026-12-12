# RIFT Proof Agent Phase 2 实验记录

记录日期为 2026 年 12 月 11 日，时区为 Asia/Shanghai。基线为 `main` 的 `99e79ed57855327729509932eeb787aaae4cf09e` 加已验收的 MVP 工作区。Phase 2 增加了无 Agent 的精确目标准备命令、可配置的单任务期限与阶段计时。实验使用原有 Strict 采信逻辑和独立 Lean 验证器。复现命令、原始 task 行、机读统计和历史材料分别见 [README](README.md)、[统一结果](results.jsonl)、[自动汇总](summary.md)和[历史输入清单](history-inventory.json)。

## 实现审查

Lean 已证明的 Adaptive 有限界可以进入 Strict 界聚合。它与 tolerance-checked primal 组合时，精确 Gap 按现有规则为 `unknown`。Strict 的 `Optimal` 或 `GapLimit` 仍取决于 Baseline 数值界。形式化最优性需要从精确可行的 primal witness 重算目标值，与同一模型的已证明界做精确比较。

现有测试覆盖 Claim 的撤回、覆盖、迟到结果和绑定错配。Proof worker 顺序复用会话，模型和目标按任务独立生成，已有上下文可能影响后续生成质量。两次原生 Strict 各到达一个任务，本轮未形成可以观测跨任务上下文影响的同一 solve 样本。任务队列采用有界 FIFO，撤回的排队项到出队才释放位置。该限制见[实验前审查](REVIEW.md)。

## A · 确定性 Lean

九个有效模型各测试一个弱界、一个最优界和一个错误界。最终 18 个成立界全部 `verified`，九个错误界全部 `disproved`，每次证伪均经独立 Lean 验证具体可行赋值。三个额外输入中，半连续变量和多个 RHS 向量判为 `unsupported`，缺失 ENDATA 判为 `invalid`。得到覆盖的数学结构包括连续 LP、半空间、多约束线性组合、纯整数取整与奇偶性、混合整数激活、0–1 Knapsack、Set Cover、带 RANGES 的十进制系数，以及具有目标偏移的有理数最大化。各类别只包含一个小模型。

首轮相同目标有 16 次 `verified` 和 11 次 `unknown`。11 项在常规 Lean 中可展开，独立 replay 报缺失候选模块的私有定理，如 `_private.Elaborate.0._proof_13`。固定版本的 `omega` tactic 会生成此类辅助定理。将候选中的 `omega` 改写为已导入的整型顺序引理后，九个反例和两个 Knapsack 证明均通过复核。原始失败行与复测行同时保留，算例数按哈希去重。

## B · 真实 Codex，人工模型

主批次 13 个任务、九个不同模型。正确的最优界有 3/9 得到证明，分别为单条线性不等式、两行线性组合、含有理数系数和常数偏移的最大化。错误界有 2/4 找到经 Lean 验证的可行反例，分别为单变量连续模型和奇偶性模型。其余 8/13 为 `unknown`。主批次未让 Agent 重新证明弱界。那些弱界的判定结果来自 A。

| 数学结构 | 最优界 | 错误界 |
| --- | --- | --- |
| LP 单行不等式 | verified | disproved |
| LP 多行线性组合 | verified | 未运行 |
| LP RANGES 和十进制系数 | unknown | 未运行 |
| 纯整数取整 | unknown | 未运行 |
| 奇偶性 | unknown | disproved |
| 混合整数激活 | unknown | 未运行 |
| 0–1 Knapsack | unknown | unknown |
| 三角形 Set Cover | unknown | unknown |
| 最大化、目标偏移和有理系数 | verified | 未运行 |

六个 `unknown` 发生在独立内核复核，占主批次失败的 75%。两次 Knapsack 为任务超时，占 25%。其中正确界在提交候选前超时，错误界到达了 Lean 阶段。诊断复核确认，整数取整缺少 `omega` 生成的私有证明，错误 Set Cover 项缺少依赖模式匹配生成的声明，带 RANGES 的 LP 项缺少私有 simp 声明。A 的控制复测表明，正确展开的推导也可能在这条边界失败。这里以独立内核的返回值为准。

同一 LP 最优界用直接推导和结构化 LP 对偶证据各运行一次，两次都 `verified`，模型与目标哈希相同。两次生成耗时 70.390 秒和 58.519 秒。该对照增加一次任务，仍是同一实例。证据形式与模型类型也同时变化的其他样本无法用于比较证据形式造成的差异。

合计 14 次真实人工算例尝试中，4 次证明成立，2 次通过反例证伪，8 次未知。六次获得 Lean 判定的任务，生成平均 69.917 秒、中位数 67.404 秒，独立 Lean 平均 10.405 秒、中位数 9.398 秒。耗时来自本机器并发实验时的实际墙钟，参见[自动汇总](summary.md)。

## B · 历史 Replay

五个有限界实例经过真实 Codex Replay，均读取发布归档保留的真实历史材料。物化时校验了目标模型字节、归档来源与 Claim evidence。历史 transcript 来自归档投影。可恢复的 workspace 包含当时生成的代码和日志，部分文件只保留删节预览。五个模型均成功导出精确模型。首轮每项预算 210 秒，五项均在原生独立验证开始前结束。原始求解的 Claim 证据和本轮 Replay 的判定分别归档。

`gfd` 增加一次 330 秒预算的同 Claim 复测，仍为 `unknown`。Agent 继续尝试用可独立检查的 Lean 项证明 18 万余列中的索引查找，生成阶段耗时 288.304 秒，期限内没有提交候选。历史 Replay 合计六次尝试、五个不同模型。

| 实例与 Claim | 历史推理 | 首轮观测 |
| --- | --- | --- |
| `gfd-schedulen180f7d50m30k18` 13，下界 1 | 单变量目标和变量下界 | Agent 找到了对应变量和正确的代数结论，尝试编写小证明。约 62 MiB Lean 目标的本地编译和查找消耗了生成窗口，未提交候选。 |
| `leo2` 310，下界 404655210 | 投影子问题和求解器界 | Agent 识别固定暖启动变量的子问题界可能无法用于全局，并检查了工作区中的解记录。未提交反例。 |
| `rmatr200-p5` 28，下界 4521 | 链归约、递推和精确枚举 | 提取了递推结构并写了审计草稿。归约与枚举覆盖未转成 Lean 证书。 |
| `neos-4338804-snowy` 82，下界 1471 | Packing 投影和 CP-SAT | 读取投影代码和 CP-SAT 日志，探索了有限 placement。未提交可独立复核的投影和求解下界证书。 |
| `sing326` 348，下界 7752932 | 凸松弛与修改版 HiGHS | 读取压缩模型、incumbent 和求解器代码及日志。未获得可供 Lean 检查的精确松弛证书。 |

`leo2` Claim 310 的 Phase 2 Codex 回放在证明生成阶段超时。后续 Phase 3 C1 对历史冻结模型的 11,100 个变量和 593 行约束完成了独立 Lean 核验，认证可行目标 `404077441.12 < 404655210`。[后续精确认证](../proof-phase3-c1/REPORT.md)

`neos-2075418-temuka`、`ns1208400`、`neos-3402454-bohle` 的所选历史 Claim 都是 infeasibility。三个模型也通过精确导出。当前 Proof Task 支持有限 dual bound，这三个 Claim 记录为 `not_run`。`ns1208400` 的历史数值反例满足 MIPLIB 容差，精确复核有八行出现 `1e-10` 违规。`bohle` 的该 Claim supporting evidence 只保留删节版本。

## C · 原生 Strict

两次使用真实 Adaptive、真实 Proof Agent、原生 HiGHS 和独立 Lean 验证入口。HiGHS 按自然时序运行。

| 实例 | Adaptive 与 Proof 事件 | Controller 与 solve 结果 |
| --- | --- | --- |
| `leo2` | 求解第 218.756 秒提交 Claim 74，界 `395046121.6`。第 221.489 秒开始生成，总求解期限 245 秒先到，任务 `cancelled`。 | Claim 未采信。最终 `time_limit`，使用 Baseline 下界与容差校验的 primal。 |
| `gfd-schedulen180f7d50m30k18` | 第 85.160 秒提交 Claim 13，界 1。精确目标归档大小约 62 MiB。第 116.779 秒开始生成，150 秒任务期限内无候选，`unknown`。 | Claim 未采信。求解于 540 秒返回 `time_limit`，HiGHS 未报告可用于聚合的界。 |

因此这两次原生运行共同实测了 Adaptive 报界、生成精确目标、启动任务、取消和未知处理。本阶段未新增一次由 Lean 验证成功并进入 Strict 聚合的原生运行。使用 Mock Adaptive、Mock Proof Agent、Mock Worker 和真实 Lean 的单独 Rust 集成复测仍通过，Controller 等待 Adaptive 结束后仍可采信已验证界。MVP 的单例真实采信也已有[验收记录](../../docs/proof-agent-validation.md)，其中人为延迟了 Baseline，计时留在该验收记录。

统一表共有 85 行。已尝试且支持精确转换的有效模型按冻结模型哈希合计 14 个，其中人工模型 9 个，历史模型 5 个，原生 Strict 的两个模型均已出现在历史组中。两次原生任务尚有阶段计时和部分 Proof token 累计值。RIFT 保存的 Adaptive token 总量与 Proof token 分开。

## 构建与回归

依赖复用已构建的 Lean 4.24.0 / Mathlib 固定版本、Ubuntu 24.04 WSL、Rust 1.96.0 和 Codex CLI 0.172.0。离线工作区构建、`rift proof check`、`cargo fmt --check`、全目标 Clippy 和 `git diff --check` 通过。工作区测试首次并行运行时一个 Observer 时序用例失败，串行复跑通过。另运行了两条实际独立内核用例和一条 Mock Strict 集成用例。附加计时字段导致 TUI 测试用枚举触发大小 lint，改用 Box 保存测试事件后 Clippy 通过。

证据形式对照第一次启动缺少 Lake 的 PATH，未生成模型、目标或 Codex turn。修正后以与原批次相同的依赖执行。启动诊断未纳入真实 Agent 的尝试分母。

## 下一阶段建议

1. 先补验证器边界的回归样本。用 A 的成对候选固定 `omega` 私有定理拒绝，给 Proof Agent 明确的可验证写法。若要接收辅助定理，先设计可由独立内核按依赖顺序重新检查的表示，并保留现有公理审计。
2. 给 Replay 增加证据清单和几个阶段计时。优先区分找到反例赋值、导出精确模型、首次检查 Lean 目标、提交候选及独立内核验证。对 `leo2` 先测试已知精确 witness 能否经 Lean 验证。对 `rmatr200-p5`、`snowy` 和 `sing326`，先明确需要归约、枚举覆盖或对偶乘子等哪一种可重检证书。
3. 用精确 primal witness 和同一目标的精确界验证形式化最优性。原生 Strict 目前只有失败与取消样本，先在可以自然留出证明窗口的实例上验证 Controller 新路径。
4. 保留一组固定的小模型并扩大每个数学类别的独立模型数。同一模型改变 Adaptive 证据形式的配对可用来观察证据作用。同一 solve 有多条可信 Claim 时，再比较复用会话和独立会话的影响。
