# RIFT Proof Agent — 研究主线与跨对话交接文档

版本：v1.0 · 2026-12-12 · Phase 3-A 完成后

用途：作为 ChatGPT RIFT Project 与本地 RIFT/Codex 仓库共享的研究纲领。本文区分长期目标、已验证事实和暂定开发计划；不能用新计划覆盖历史结果。每一阶段完成后更新状态、证据索引、开放问题和下一阶段任务。研究方向的重大变更需与研究者讨论确认。

## 1. 北极星：求解时算法设计与求解时证明构造

原版 RIFT 的 Adaptive 在求解时自主分析 MIP、设计并运行算法，产生 primal/dual bounds 等数学结论。现有数值 Checker 能检查候选解，但 Adaptive 全局界的 supporting evidence 和一致性检查并不足以保证全局有效性。研究目标是在保留 Adaptive 自由算法设计能力的前提下，使其数学结论获得独立、可审计、机器可检查的形式化认证。

目标不仅是实现 Lean 插件、提高小算例通过率或开发固定证书检查器，而是研究 **Solve-Time Proof Construction / Proof of Optimization Results**：针对求解过程中动态产生、方法未知的全局优化结论，自主发现证明路径，验证数学推导与必要的计算过程，最终得到绑定原始模型的数学定理。

对最小化 MIP，原始精确模型 M、可行域 F(M)、目标 f_M、Adaptive 声称下界 L：

- 证明：∀ x ∈ F(M), f_M(x) ≥ L。
- 证伪：∃ x ∈ F(M), f_M(x) < L。
- 未找到证明或反例不等于证伪；unknown 是能力、证据或预算不足等的非判定结果。
- 最大化归一化为最小化方向；原始 offset、整数性、有限/无限界和精确系数不得遗漏。
- 未来扩展不可行性、无界性与精确最优性；现阶段以有限 dual bound 为主。严格最优性需要同一精确模型下的可行 witness、有效下界及精确目标值相等。容差可行解与精确下界不可直接混作严格最优性证明。

## 2. 当前架构与不可放弃的原则

Baseline（原生求解器）与 Adaptive（自主设计算法）并行运行；Controller 创建 ProofTask 并管理采信；Proof Agent 独立异步运行，读取 Adaptive 工作区、可见 transcript、程序、日志和 supporting evidence。Adaptive 无权读取 Proof 工作区；Proof 不得修改 Adaptive 文件或通过其 report 通道注入 Claim。已实现沙箱权限隔离。不要把 transcript 当成完整的模型内部推理。

Controller 确定要证明的命题，不规定证明方法。由确定性的 GMP 精确模型导出器和 Lean target generator 构造受保护目标；原始 MPS 系数以有理数保存，变量在实数上量化并施加整数性。现有 report 的 f64 bound 按实际 binary64/dyadic 值解释，不能偷偷改成自然语言所暗示的十进制有理数。模型、目标、候选和任务身份需绑定。

Proof Agent 是不可信的证明构造者；Lean elaborator 展开 tactic；独立 fresh kernel 才负责验证声明和根目标，审计传递公理；Controller 只依据有效且匹配的 receipt 采信。当前允许的公理为 propext、Classical.choice、Quot.sound，不接受 sorryAx、任意新增公理或扩大信任的 native_decide。精确 MPS 导出器、受保护目标生成器、固定 Lean/Mathlib 和独立验证器仍属于可信链条；不是对整个系统的端到端已形式化验证。

Off 保持原版行为；Shadow 记录验证结果但不改变原采信逻辑；Strict 只将验证通过的 Adaptive 有限界纳入正式聚合，Baseline solver_reported 规则保持独立。Strict 不是全系统 Lean 认证。异步队列和预算必须避免阻塞 Adaptive；迟到、撤回、错绑结果不能错误提升。

暂不引入 RPX。自由 Lean 证明能力始终保留；新增数学证书是 Agent 可选择的通用工具，不应替代自主推理。不要为了某个历史实例无限扩展专用证书或降低验证标准。

## 3. 三条互补证明路径

### P1 Direct Formal Proof（直接数学证明）

Agent 阅读模型及 Adaptive 推理，利用 Lean 直接证明不等式、整数取整、计数关系、组合结构等。可以沿用 Adaptive 的思路，也可以寻找完全不同且更简单的证明。目标是证明 Claim，不要求每次都验证 Adaptive 原算法源码。

扩展：Compact Target。只保留与证明相关的原始约束、变量域，且保持完整目标支撑、方向、offset。Lean 证明 F(M) ⊆ F(S)（或通过明确投影得到切片可行性），以及目标一致性；切片下界由定理提升为原始模型下界。切片上的反例不能直接证伪原模型，必须在完整原模型重检。共享可信精确模型、结构化只读查询及缓存可减少准备开销，评价端到端时间而非仅文件大小。

### P2 Certificate Discovery（数学证书发现与检查）

Agent 从 Adaptive 的工作记录发现或构造结构化证书，通过已在 Lean 证明正确的检查器生成原始 Claim 定理。

- Exact Primal Witness：精确有理赋值检查全部变量域、整数性、所有行与目标值。支持证伪及未来精确最优性。先验证已知 witness，再测试自主发现；二者分开统计。
- Rational LP Dual Certificate：从原模型有限线性侧构造非负有理乘子，检查全目标系数及精确 RHS 下界。浮点数只能提出候选；残差与目标严格重检。若证得弱界，只作为独立较弱 Claim 记录，不能宣称原 Claim 已证实或被证伪。
- 未来可能扩展取整、切割、分支等通用数学规则，但以真实失败为驱动。

### P3 Computational Proof（计算型证明，长期重点）

当 Claim 依赖枚举、动态规划、分支定界、CP-SAT 或模型变换时，不能只检查算法的抽象描述，也不能把求解器日志当成公理。若沿用 Adaptive 的计算作为证明依据，需要同时认证 **算法/数学推导的正确性** 与 **具体执行结果及其和原始 Claim 的绑定**。

通用分解：设原始模型 M、抽象或归约后的搜索空间 S、映射 φ、辅助目标 g。证明对每个原可行解 x，有 φ(x) ∈ S 且 f_M(x) ≥ g(φ(x))；再证明 ∀ s∈S, g(s)≥L，组合即得 M 的全局下界。更复杂算法可采用等价的覆盖/界关系，不强求同一种映射。

必须区分：
1. Reduction / reformulation soundness：原可行解到搜索空间的覆盖，目标关系方向正确；不能把限制子问题当松弛。
2. Algorithm soundness / completeness as needed：状态、递推、分支覆盖、剪枝理由和界传播正确；任何被排除的原可行解均有合法理由。
3. Execution certificate：具体输入、状态值、叶节点界、计算表或搜索轨迹经精确可重检计算认证，与上述抽象定理、模型和 Claim 绑定。算法定理本身不证明本次运行正确；日志或返回值本身也不证明算法正确。
4. Composition：最终独立 Lean 验证原始模型的目标定理，而非仅证明变换模型上的结论。

例：DP 证明状态定义及递推/覆盖，再核对本次状态表与基例、最终界；B&B 证明分支覆盖、每个叶的局部界/不可行性及全树聚合；枚举证明覆盖、剪枝合法性与每个区域的界；求解器调用需有可重检证书或独立重算，不信任 OPTIMAL 字符串。可以在 Lean 中定义计算并证明其规格，或者由不可信程序生成证书、由 Lean 已证明 soundness 的检查器验证。无需默认验证 Adaptive 的每行 C++/Python，也不强求完全复现其实现；如果另有独立证明，原数学 Claim 仍可认证。

长期研究重点：寻找少量通用且可组合的证明规则，将任意算法产生的证据映射到可复核的数学结构；在验证开销过大时再研究 proof reflection、分块证书、可信边界内的高效表示，以及 RPX 的具体角色。不要在尚无实验依据时选择一套包罗万象的证书语言。

## 4. Research Questions（持续保留）

| RQ | 问题 | 评价方式 |
|---|---|---|
| RQ1 Autonomous Formalization | Agent 能否将 Adaptive 的数学推理与算法计算转化为可验证证明？ | 按证明结构统计候选生成率、独立判定率、失败阶段；区分直接推导和计算型证明 |
| RQ2 Evidence Reuse | Adaptive 的 evidence、workspace、transcript 能带来多少收益？ | 固定模型和目标，模型+界 / +evidence / +workspace / +transcript 消融，控制模型、预算和随机性 |
| RQ3 Proof Coverage | 真实 RIFT 有限界有多大比例能被认证或证伪？ | 代表性 Claim 集合；全体和支持范围内分母分别报告，verified/disproved/unknown/not_run 分开；正确与错误 Claim 标签需独立证据 |
| RQ4 Computational Efficiency | 证明开销能否适配真实 MIP 求解预算？ | 冷暖模型准备、证据检索、生成、elaboration、kernel replay、总墙钟、token、内存及包大小 |
| RQ5 Solver Reliability | Strict 如何改变错误采信、求解质量和运行成本？ | Off/Shadow/Strict 配对，区分在线和事后认证，记录终止来源、界强度、超时和可信状态 |
| RQ6 Computational Proof（对 RQ1/RQ4 的进一步细化） | 能否同时认证算法正确性、搜索覆盖与具体计算结果，并将其组合回原 MIP 的界？ | 分解测试归约、算法 soundness、执行证书、最终组合；对比直接证明和证书式验证的开销 |

RQ6 是本次明确增加的研究问题，非已经取得的结果。最终研究应围绕这些问题组织，不以单个小算例的通过率替代科研证据。

## 5. 截至 Phase 3-A 的实证状态

- MVP：FIRST 两变量实例完成真实 Adaptive→Proof Agent→独立 Lean→Controller 采信下界 4 的闭环。人为延迟 Baseline，最终 optimal 由数值 Baseline 同值下界支持；不是 Lean 独立终止或性能证据。仅一个不同真实实例。
- Phase 2：人工主批次 13 项（9 个模型），3 verified、2 disproved、8 unknown；追加证据对照后 14 项（4 verified、2 disproved、8 unknown）。8 个 unknown 中 6 个独立复核失败，2 个 Knapsack 超时。5 个不同历史模型的 6 次 Replay 全部未获得判定；两次自然时序 Strict 未产生新 Lean 采信。三条不可行性历史 Claim 超出当前范围。
- Phase 3-A：Wire V2 传输根表达式及可达辅助声明依赖闭包，在 fresh kernel 重建依赖图、逐条检查并审计公理。支持候选 theorem 与安全 definition，部分 opaque、inductive、recursor、unsafe/partial 等候选声明仍不支持。未修改 B/C/D。
- 恢复 3/6 旧候选，模型/目标/候选哈希匹配，V1 unknown→V2 两 verified、一 disproved；其余三份缺失，保留原判定。实际报告注明 BLAKE3，不在未核验时硬编码哈希算法。
- 六条定向真实复测（5 个不同人工模型）：5 verified、1 disproved。同一新候选字节配对 V1 仅 1 项判定，V2 6 项判定，5 项差异归因于验证器。旧服务实际模型路由不明，因此跨阶段 Agent 变化不是严格固定模型实验。新批次平均生成 77.809s、独立复核流程 9.336s、总任务 90.820s；复核流程并非纯 kernel 耗时。
- 确定性回归 18 个真界+9 个错误界+3 异常输入均符合预期（30/30），并非 30 次 Agent 自主证明；82 项常规回归及额外独立 kernel/Mock Strict 测试通过。Knapsack 的 V2 包约 30.95 MB，当前 32 MiB 上限提示证明产物规模仍有瓶颈。
- 结论：方案具有工程可行性，已实证修复一个重要验证器缺陷；尚未证实大规模泛化、在线效率、证伪真实 MIP、完全形式化最优性或计算型证明的可行性。Phase 3-A 定向样本不可用于估计整体证明成功率。

## 6. 关键历史实例（保持诊断价值，不要求全部一次解决）

| 实例 | 目标/问题 | 后续方向 |
|---|---|---|
| leo2 Claim 310 | 声称下界 404655210；已有独立有理数复核的可行值 404077441.12，11100 列、593 行；尚未 Lean 证伪 | C1：已知 witness 认证，再做 Agent 自主发现对照 |
| gfd-schedulen180f7d50m30k18 Claim 13 | 下界 1，数学推导简单；227535 列、457985 行、1233372 非零项；目标 64154052 字节 | B：共享模型、最小切片、Lean 提升，端到端冷暖测量 |
| sing326 Claim 348 | 7752932 来自变换后 MIP 分支定界，不是原 LP 界 | C2 仅报告原 LP 实际可证界；长期考虑归约与 B&B 计算型证书 |
| rmatr200-p5 Claim 28 | 下界 4521，链归约、递推、精确枚举 | P3 首选研究对象之一；分解数学归约、覆盖与计算正确性 |
| neos-4338804-snowy Claim 82 | 下界 1471，Packing 投影与 CP-SAT | P3：投影 soundness 与可重检搜索证据 |
| neos-2075418-temuka / ns1208400 / neos-3402454-bohle | 所选历史 Claim 是 infeasibility；ns1208400 存在精确与容差语义差异 | 当前 not_run，不算有限界任务失败；以后扩展 |

## 7. 下一阶段决策（Phase 3-B/C1）

优先在真实大模型打通两个互补目标：已知反例的精确 Lean 检查（leo2）与简单真界的紧凑形式化（gfd）。先 C1；若大规模 witness 检查依赖 B1 的模型复用或表示，允许先做必要的最小公共基础，记录其独立影响。C1 离线验收后再测试 Agent 自主发现。B 先缓存/共享模型，再最小目标支撑切片，再按瓶颈扩展查询和索引。B 的最终根仍为原模型全局界，不是切片孤立结论。

同时为 P3 保留低成本的设计调查：阅读 rmatr200-p5 真实历史 evidence，拆解归约、覆盖/递推/剪枝及计算结果需要的证明义务，列明证据是否存在、缺失项、可复用 Lean lemma、最小概念验证及其失败条件。不要在这一阶段实现完整 DP/B&B/CP-SAT 认证框架，不要把调研当作已成功证明。C2、精确最优性、D 和 RPX 依据新实验后续决定。

每个阶段：固定基线→确定性正反测试→固定目标前后对照→真实 Agent Replay→报告瓶颈。所有原始候选、目标、模型、证书、版本、命令和 transcript 保存在持久归档中；大文件按哈希去重。不同任务、模型和重复运行分母分开。记录失败阶段，未找到证据不等于证据不存在。

## 8. 跨对话交接规则

本文件是长期主线，最新实验报告是事实状态的依据。新对话先读本文件与最新报告；如有冲突，保留历史并显式指出。不得将设计当实现、离线成功当在线采信、人工证书检查当 Agent 自主发现、子问题下界当原问题下界。后续每次交付更新阶段状态、证据索引、未解决问题；对 RQ 或架构原则的实质变更先讨论确认。

建议在 RIFT 仓库保存为 `docs/proof-research-mainline.md`，并将同一文件添加到 ChatGPT RIFT Project sources；不依赖单一对话记忆。新对话首句可用：“先读研究主线文档和最新阶段报告，区分已实现/已验证/计划，延续三条证明路径和 RQ，当前任务是……”。

## 9. 依据与限制

本节基于 RIFT 原论文、研究讨论和截至 Phase 3-A 的记录。后续阶段的结果见本文件新节及其链接报告。[RIFT 原论文](https://arxiv.org/abs/2612.10892) · [Proof Agent 文档](proof-agent.md) · [早期验收记录](proof-agent-validation.md) · [Phase 2 报告](../benchmarks/proof-phase2/REPORT.md) · [Phase 3-A 报告](../benchmarks/proof-phase3-a/REPORT.md) · [阶段设计](proof-agent-phase3-design.md)

## 10. Phase 3-B/C1 实验更新（2026-12-12）

- **Direct Formal Proof，RQ1、RQ2、RQ4。** gfd Claim 13 的下界 1 已在 227,535 列、457,985 行的完整原 MIP 上通过独立 Lean。共享模型的冷构建为 8.042 秒，单条 Claim 源为 986 字节。固定确定性证明从模型准备到判定用时 36.654 秒。真实 Agent 自行写出的候选在 210 秒回放中未完成回合，其原样候选经独立复验也得到 `verified`。回放与复验分开计时。证据覆盖目前的单一非零目标列切片。[B 报告](../benchmarks/proof-phase3-b/REPORT.md)
- **Certificate Discovery，RQ1、RQ2、RQ4。** 通用有理数见证检查验证全部原始列、行、整数域和规范化目标。leo2 Claim 310 的 E1 已在完整冻结模型上由独立 Lean 内核证伪。证书给出精确可行值 404077441.12，低于声称的下界 404655210，单任务墙钟 394.102 秒。最终 E2 中，真实 Agent 自选证书接口，提交给定见证，同一任务内独立复核得到 `disproved`，用时 585.575 秒。仅给历史 Adaptive 证据的 E3 在搜索和修复赋值阶段超时。已知见证的独立核验、证据利用和自主搜索各自记录。[C1 报告](../benchmarks/proof-phase3-c1/REPORT.md)
- **Computational Proof，RQ6。** 从 rmatr200-p5 Claim 28 的实际 Adaptive 材料分解了规约健全性、搜索覆盖、算法正确性、执行认证和界的组合。对照了 200 条链和 40,000 项秩值，并以精确整数重算了一个归档可行解的目标 4521。全局下界仍缺少 Lean 可复核的搜索覆盖与执行证书。设计文件保留了历史剪枝与独立复算剪枝的区别，并给出 15 个选择的有限概念验证规格。[调查报告](computational-proof-rmatr200-p5.md)
- **覆盖与求解可靠性，RQ3、RQ5。** 这批真实大模型实验针对两个已知目标，重复回放沿用各自模型身份。阶段计时属于离线认证及历史回放。对总体 Claim 覆盖率和原生 Strict 求解开销仍需专门取样。
