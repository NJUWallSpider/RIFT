# RIFT Proof Agent Phase 3 设计审查

日期为 2026 年 12 月 12 日，时区为 Asia/Shanghai。审查基线是 `main` 的 `99e79ed57855327729509932eeb787aaae4cf09e` 加已经验收的 Phase 2 工作区。本文供实施前确认。本轮只读审查源码与归档，尚未修改实现或重新运行实验。[Phase 2 报告](../benchmarks/proof-phase2/REPORT.md) · [统一结果](../benchmarks/proof-phase2/results.jsonl)

设计确认后的实现、原件恢复与复测事实见 [Workstream A 报告](../benchmarks/proof-phase3-a/REPORT.md)。

## 1. 现状与失败定位

| 实测现象 | 当前实现与设计影响 |
| --- | --- |
| 六个真实人工算例在独立复核失败 | elaborator 将候选的单个证明表达式序列化。常量节点只有名称和 universe 参数。新内核加载受保护目标后看不到 elaborator 生成的私有声明。诊断分别见 `omega` 的 `_proof_13`、依赖模式匹配的 `match_12`、`simp` 的 `_simp_13`。这些错误先于公理审计。 |
| `gfd` Claim 13 能识别单变量下界，真实 Replay 仍超时 | 每条任务重复校验冻结模型、精确导出并渲染全模型。Lean 的可行性定义通过全长列表访问变量。持久原生会话 `738aa3e6-84b1-4641-9bbb-56b19054cb9b` 的目标实测为 **64,154,052 字节**。冻结模型含 227,535 列、457,985 行、1,233,372 个非零项。约 18 万对应证明尝试中访问的列位置。 |
| `leo2` 有已知反例，`sing326` 有求解日志 | 当前证明接口只有自由 Lean 证明项。前者已有可精确检查的赋值来源，后者的历史界来自变换后 MIP 的分支定界。两者需要不同证书。 |
| 原生 `leo2` 求解截止时 Proof Task 正在生成 | Controller 将任务期限裁剪到求解期限。运行时以同一求解终止流程取消 Proof worker。任务结果即使已有证明，也须在 Controller 截止前到达。 |
| 已正式采信的 Adaptive 界与容差 primal 无法宣告形式化最优 | 数值路径从不同来源选取界，可能优先同值的 Baseline。遇到 Lean 界与容差 primal 时精确 Gap 为 `unknown`，当前没有精确 primal receipt。 |

[Elaboration](../proof-lean/VerifierElaborate.lean#L18) · [Wire](../proof-lean/RIFTProof/Wire.lean#L59) · [独立 replay](../proof-lean/VerifierReplay.lean#L13) · [目标生成](../crates/rift/src/proof/exact.rs#L10) · [模型语义](../proof-lean/RIFTProof/Model.lean#L21) · [任务期限](../crates/rift-core/src/controller/proof.rs#L23) · [Strict 决策](../crates/rift-core/src/controller/decision.rs#L57) · [历史清单](../benchmarks/proof-phase2/history-inventory.json)

### 六个原始失败候选

| 实例 | Claim | 原候选 BLAKE3 前缀 | Phase 2 |
| --- | --- | --- | --- |
| `ip_rounding` | `optimal` | `a0df20d4` | unknown |
| `ip_parity` | `optimal` | `a842e5ea` | unknown |
| `mixed_activation` | `optimal` | `5ea17101` | unknown |
| `triangle_set_cover` | `optimal` | `87471c3a` | unknown |
| `triangle_set_cover` | `wrong` | `29cc4fe8` | unknown |
| `lp_ranged_decimal` | `optimal` | `6fdf71bc` | unknown |

完整候选、目标与模型哈希已记录。结果表中的路径指向 WSL 的 `/tmp/rift-proof-phase2`，本次检查六个目录均已不存在。在工作区、持久 RIFT 会话和可读的 Phase 2 Codex 日志中也未找到匹配候选哈希的原件。原生 Strict 的两个持久会话仍在，仓库仍保留一个可离线复现私有 `omega` 声明问题的原始诊断项。A 首先检查可恢复的备份。只有模型、目标和候选字节分别与原哈希一致才计为原件复验。五个成立界和一个错误界的预期判定分别为 `verified` 和 `disproved`，实际值由新内核决定。若仍找不到，六条保留原结果并标注 `not_run / archived_candidate_missing`，另用无 LLM 的确定性样本验证同类缺陷。新实验的完整 transcript、冻结标识、候选及验证结果保存在选定的持久实验目录。[Phase 2 完整哈希](../benchmarks/proof-phase2/results.jsonl) · [已有诊断项](../benchmarks/proof-phase2/diagnostics/omega-private-counterexample.lean)

## 2. A · Independent Verifier

**建议采用方案 A：受限数据包携带完整声明依赖闭包，独立内核逐条重检。** 保持现有 `Candidate.lean` 的极性标记和单一证明项。elaboration 仍在现有隔离进程内运行 tactic。

1. V2 wire 数据包含根表达式和根可达的候选声明。闭包遍历根表达式及各声明的类型、值，同时处理 `.const`、`.proj` 和各声明作用域内的 universe 参数。可信叶节点来自独立 replay 实际使用的固定导入环境，避免把 elaborator 自带的额外声明误认为已导入。
2. replay 从相同受保护目标与固定库启动 fresh environment。它独立计算依赖图与拓扑序，拒绝未声明引用、名称冲突、重复、循环、越界变量、metavariable、无关声明和超限数据。支持安全的定理和定义，包括模式匹配生成的定义。其它必要的安全声明须逐种确认有可由内核重检的表示。若依赖于新 inductive 组，则提交原始组声明交给内核生成 recursor 和构造子。未知或尚未实现的种类返回 `unsupported`。
3. 所有新声明以 `addDeclCore(..., doCheck := true)` 加入。控制器选择根名称、极性和原始 theorem 类型，数据包不携带可替换的 goal。候选不得提交 axiom、unsafe 定义或覆盖可信名称。保留对 `sorry`、`admit`、`native_decide` 的限制。内核成功后审计根的完整声明依赖，唯一允许的公理仍为可信环境中的 `propext`、`Classical.choice`、`Quot.sound`。receipt 由独立进程产生，绑定模型、目标、候选和校验器版本。

方案 B 可隔离重编译完整候选模块并作为新的 elaboration 输入方式。编译结束后，仍须提取依赖并按方案 A 的同一边界独立检查。直接导入候选生成的 `.olean` 或只审计其中命名 theorem，会将模块装载与候选声明扩大到采信路径。Phase 3 优先保留现有候选格式。

拟修改 `proof-lean/VerifierElaborate.lean`、`RIFTProof/Wire.lean`、`VerifierReplay.lean`、`crates/rift/src/proof/verifier.rs`。测试覆盖私有 `omega` 定理、simp 辅助声明、模式匹配、多个 `have` 与传递依赖、polymorphic helper、直接与传递未批准公理、不完整闭包、错误目标与资源上限。保留现有防篡改、错绑和独立内核测试。[旧归档复验入口](../crates/rift/src/proof/command.rs#L453) · [隔离实现与测试](../crates/rift/src/proof/verifier.rs#L172)

## 3. B · Compact Target

### B1 · 共享可信模型

从冻结 MPS 生成一个不可变精确快照，缓存键包含冻结模型哈希、导出语义及格式版本。可信 Lean 产物另绑定 Lean、依赖库和生成器版本。会话内重复 Claim 复用，缓存经哈希、维度和文件一致性核验后原子发布。Claim 文件只包含指向可信快照的引用、界、极性和目标。新版 `target_hash` 绑定实际导入的模型与目标内容，而旧任务按 V1 原样重生并核对原哈希。Phase 3 最先测同一模型的冷准备与后续 Claim 的复用。

### B2 · 切片与证明提升

令完整模型为 `M`，切片为 `S`，赋值保留原始列索引。证据只用于挑选原行、列和上下界。`S` 始终保留完整的非零目标支撑、精确系数、目标偏移及方向。保留一行时带上该行全部非零项、双侧有限界和原始行号。保留的列限制与变量类型取自快照。切片可移除一部分约束或整型条件，移除操作由构造类型和检查器显式表达。

Lean 检查保留的数据与原模型索引内容相等，并对完整目标做精确一致性检查。以 `checkSlice_sound` 证明 `Feasible M x → FeasibleSlice S x` 以及 `CanonicalObjective M x = CanonicalObjectiveSlice S x`。将上述两条与 `SliceValidLowerBound S L` 组合，独立内核最终仍生成 `M.ValidLowerBound L`。切片可行赋值用于证伪时，须经 C1 在完整 `M` 上检查。

共享可信模型采用可按块或索引树取值的表示，Lean 证明查找结果对应原始行列。独立 verifier 用已检查的索引查找和目标一致性证明连接切片，无需在每次查询时归约整张模型。Agent 可以只展开短切片。若提升证明无法建立，回退到完整目标或记录此次任务未获认证。gfd 的最小切片从全目标支撑和对应变量域开始，选择零条约束行。测试加入遗漏非零目标、改变偏移或符号、篡改原行、遗漏行非零项和错误列映射。

### B3 · 精确查询与测量

在 Proof sandbox 内提供控制器绑定的只读查询，支持维度、方向和偏移、行列索引或名称、精确上下界、目标项及行列非零元。结果分页。精确数以有理字符串显示，冻结模型原始索引为主键，名称歧义显式拒绝。查询结果用于生成证明，最终提升通过受保护模型与 Lean 检查。

拟修改 `crates/rift/src/proof/{exact,mod,service,command}.rs`、`crates/rift/src/agent/proof.rs` 和 `proof-lean/RIFTProof/Model.lean`，新增索引、切片及查询模块。gfd 对照先固定同一模型、Claim 和精确语义做离线冷暖测量，再用真实历史 Adaptive 资料运行。记录旧目标字节、新 Claim 与共享模型字节、实际加载的切片字节、精确导出与准备、共享编译与单目标编译、Agent 生成、独立复核、候选与判定。Phase 2 未单列的编译耗时以同环境重测补上。[当前每任务导出](../crates/rift/src/proof/mod.rs#L80) · [任务准备](../crates/rift/src/proof/service.rs#L234)

## 4. C · 两类精确证书与最优性

证书使用有版本的精确数据。统一外层为 `{schema_version, kind, model_hash, semantics_version, claim_id, target_hash, payload}`，运行时继续核对完整 `ProofBinding`。两个 payload 分别为 `{values: [Rational]}` 和 `{multipliers: [{side, index, lambda: Rational}]}`。数据使用规范有理数 `{num, den}`，整数以字符串传输，分母严格为正，解析时限制大小、检查规范性和索引。外层哈希用于绑定可信任务，数学判定由 Lean 对同一受保护模型完成。Rust 可预筛选和规范化，Lean 对输入条件及结论重检。

### C1 · Exact Primal Witness

- 初始格式为按冻结列索引排列的全量赋值。检查长度、所有变量上下界、整数列分母为 1、所有行的两侧界，并以原精确系数、方向和偏移重算规范化目标 `U`。
- `checkWitness_sound` 将 `checkWitness M w = some U` 提升为 `∃ x, M.Feasible x ∧ M.CanonicalObjective x = U`。再以精确 `U < L` 产生正式 `Disproved`。`U = L` 可用于最优性，证伪要求严格小于。
- `leo2` 使用与冻结历史模型列顺序匹配的已知精确赋值。由 Lean 核验完整的 11,100 列与 593 行，预期 `U = 404077441.12 < 404655210`。单独记录提供见证的离线认证与真实 Agent 自主发现。[本地证书准备](../benchmarks/proof-phase3-c1/INPUTS.md) · [精确认证结果](../benchmarks/proof-phase3-c1/REPORT.md)

### C2 · Rational LP Dual Certificate

- 每个乘子含 `{side, index, lambda}`。`side` 为行下侧、行上侧、列下界或列上界。只允许现有有限侧，上侧取负号，统一为 `a_i · x ≥ b_i`。Lean 检查 `λ_i ≥ 0`，以完整目标向量为基准检查每一列的精确等式 `Σ_i λ_i a_i = s · c`，并检查 `s · offset + Σ_i λ_i b_i ≥ L`。`s = 1` 对应最小化，`s = -1` 对应最大化。
- `checkDual_sound` 将 `checkDual M L cert = true` 提升为 `M.ValidLowerBound L`。证明使用原 MIP 可行赋值满足的线性侧，对这些不等式作非负加权。第一版只使用原模型可核对的线性侧。任意预处理、替代目标、凸化约束或跨分支的界需要另外的 Lean 正确性证据。
- 浮点 duals 只用于提出有理乘子。精确计算剩余目标系数，必要时用现有有限列界以非负乘子补残差，或者通过有理数重建基。缺失所需侧、残差未归零或认证值不足以支持 Claim 时返回相应诊断。
- `sing326` Claim 348 的 7752932 来自历史变换模型的 MIP 分支定界。归档日志记录了早期 7717674.801189 与处理 2227 节点后的 7752934.825021，数值日志无法充当原 LP 的精确乘子。从已归档数值资料和原 LP 提取候选，报告原模型上实际能认证的独立下界。若只证出较弱界，另建目标并保留 Claim 348 的原判定。一个较低目标值的 LP 可行点仅说明该 LP 松弛无法证明此界。[Claim 与来源清单](../benchmarks/proof-phase2/history.json#L65)

两个检查器用 Lean 可由内核复核的有理数计算与 soundness 定理生成证明。大型输入使用精确稀疏遍历和分块计算，子结果由 Lean 合并。接收端仍生成受保护目标的独立核验 receipt。测试覆盖篡改赋值、约束、整数性、目标和偏移、等于界、错误哈希、负乘子、缺失侧、浮点候选与精确残差不符、最大化方向。

### 精确最优性

单独保留精确 primal 和 Lean dual receipt，核对两者都有效、未撤回、未迟到，且绑定同一原模型、精确语义和目标归一化。由 Lean 组合见证、`U`、有效 `L` 及有理数等式 `L = U`，证明原 MIP 存在全局最优解。只有该组合 receipt 可触发带 `lean_verified` 信任的 `optimal`，结果附两个证明来源和精确目标值。`L < U` 时保留两个证书，`L > U` 时记录可信输入不一致并保留材料。容差 incumbent、数值界的同值排序，以及显示时的浮点舍入都不参与等式。已有 binary64 Claim 继续表示其精确 dyadic 值。若紧界无法用 binary64 精确表示，将来可版本化新增有理 Claim，旧界继续按原格式解读。

拟新增 `proof-lean/RIFTProof/Certificate/{Witness,Dual}.lean` 与 `crates/rift/src/proof/certificate.rs`，更新 `crates/rift-core/src/{proof,result}.rs` 和 `controller/{proof,decision}.rs`。最优性单独提交，覆盖双 receipt 到达顺序、撤回、不同目标哈希与模型绑定、数值看似相等但有理数不等、最大化偏移和仅有容差 primal。[现有界的精确数值语义](../crates/rift/src/proof/exact.rs#L122)

## 5. D · 求解、认证和任务预算

- `solve_time_limit` 控制 Baseline、Adaptive 和 Observer 的求解阶段，兼容现有 `--time-limit`。`proof_grace_seconds` 默认零，保持现有终止与 lane 自然结束时等待在途任务的行为。启用正值后，求解截止或正常提前关闭即停止求解车道和新任务准入，已入队的任务可继续至认证截止。用户直接取消或致命会话错误立即停止两阶段。
- `task_timeout_seconds` 从任务入队计时，包含排队、准备、生成和验证，兼容旧 `--proof-task-seconds` 与 `proof.task_seconds`。不可变绑定期限取任务自身期限和配置的求解截止加 grace 的较早者。正 grace 下若求解提前关闭，以实际关闭时刻加 grace 再限制运行和 Controller 接收期限。`generation_timeout_seconds` 与 `verification_timeout_seconds` 分别从各阶段起点计时，并受有效任务期限约束。默认阶段期限仍由总任务期限约束。
- 保留单 worker 与有界 FIFO。Controller 只接收仍 pending、绑定完整、到达时刻严格早于所有相关期限的结果。撤回取消对应任务。迟到、重复或错绑结果留审计记录，不能恢复已撤回 Claim。在 grace 中更新有效证书，数值终止和 Lean-certified optimality 各按自己的规则发出。届满后记录任务终态并结束认证。
- 终态区分 `verified`、`disproved`、`agent_timeout`、`verifier_rejected`、`unsupported`、`cancelled`、`not_run`、`error`。结构化原因再区分没有候选、队列或总任务期限、验证期限、全局求解期限与具体拒绝步骤。读端继续接受旧 `unknown`，保留已有 CLI 退出码约定。
- 记 `solver_wall_ms` 到求解关闭，`certification_wall_ms` 为关闭至最终认证决策的追加墙钟，清理单列。每条任务独立记录排队、准备、启动、生成、目标编译、elaboration、kernel replay 和端到端时间。与求解重叠的 Proof 工作计入任务阶段，追加认证墙钟与求解墙钟可相加。

拟修改 `crates/rift/src/{config,cli}.rs`、`runtime/{mod,driver}.rs`、`proof/{mod,service}.rs`，以及 `crates/rift-core/src/controller/{mod,claims,proof,decision}.rs`、`proof.rs`、`result.rs` 与结果 schema、TUI、CLI benchmark 消费端。用可控时钟测试零 grace 兼容、截止边界、grace 内采信、队列等待、任务和阶段超时、撤回和迟到、显式取消、自然早结束和两阶段清理。最后以真实 Adaptive、Proof Agent 和原生 solver 做一次有独立预算的 Strict 运行。[运行循环](../crates/rift/src/runtime/driver.rs#L233) · [队列与任务](../crates/rift/src/proof/service.rs#L49) · [现有结果计时](../crates/rift-core/src/result.rs#L63)

## 6. 独立验收顺序

| 顺序 | 独立提交及证据 |
| --- | --- |
| 1 · A | 离线核对 Phase 2 六份原候选的恢复状态，能恢复的按原哈希做改前改后对照。同时通过确定性依赖闭包测试。 |
| 2 · C1 | 以已知 `leo2` 见证得到同一目标的 Lean 判定，记录准确目标值、失败探针与独立验证时间。 |
| 3 · B | 分别比较 B1 共享、B2 切片和 B3 查询。固定 gfd Claim 13 与原精确语义，记录确定性对照和真实 Replay。 |
| 4 · C2 | 先跑小型正反证书，再记录 `sing326` 原 LP 的实际可证界和历史 Claim 348 的结果。 |
| 5 · 回归及精确最优性 | 保留 Phase 2 九模型和拒绝探针，扩展 Knapsack、Set Cover 的 Lean 证明，再验收精确双 receipt 组合。 |
| 6 · D | 先完成时钟与生命周期回归，随后跑原生 Strict，保留 proof deadline、solver wall、certification wall 和最终采信证据。 |

每阶段单独保存命令、版本、机读结果与基线对照。真实 Agent 试验归档实际使用的 Adaptive 材料、完整 Proof transcript、model/target/candidate 哈希与独立 verdict。Phase 2 原始结果作为只读基线，新结果追加到 Phase 3 目录。阶段完成后再归因性能变化。

设计确认后从 A 开始。待确认的实施基线为依赖闭包重检、由 Lean 将切片界提升到原模型、`sing326` 认证实际可证的原 LP 界，以及显式启用的认证宽限期。
