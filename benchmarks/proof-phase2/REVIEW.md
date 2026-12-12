# RIFT Proof Agent Phase 2 实验前审查

基线为 `main` 上的 `99e79ed57855327729509932eeb787aaae4cf09e`，加工作区内已完成验收的 MVP 改动。本审查先于 Phase 2 实验，下面的风险判断来自源码和 MVP 验收记录。

| 审查项 | 当前行为与风险 |
| --- | --- |
| Strict 终止 | `lean_verified` 的 Adaptive 界能成为有效 dual bound。`Controller::reconsider` 在该界最强时将数值终止判定交给 Baseline 的数值界。单独的 Adaptive 证明当前无法触发 `Optimal` 或 `GapLimit`。双车道退出时，Controller 等待在途任务，再决定是否 `Exhausted`。 |
| exact dual 与 tolerance-checked primal | 两者的组合按设计给出 `Gap::Unknown`。Controller 保留原精确界，避免按容差可行解截断。相同数值的证书在输出聚合上遇到 Baseline 界时，当前同值优先 Baseline。审计精确界要查询 Claim 台账和 `proof_status_changed`。 |
| 精确 primal witness | 正式最优性需要同模型的精确可行赋值、以原始有理系数重算的精确目标值，以及与已证明界的精确比较。当前 MIPLIB 解检查输出带容差的检查结果和 `f64` 目标。阶段内保留保守判定，先用实验证据判断精确 witness 的优先级。 |
| 同一会话多任务 | 单 worker 顺序复用一个 Codex Proof thread。每个任务的目录和候选路径唯一，取消、超时或异常后会关闭旧 thread。下一轮仍可看到此前对话，而且可读取保护目录中的旧任务。旧推导和工具产物可能影响后续生成质量。独立 Lean 验证按当前目标、模型哈希和 Claim 绑定，可拒绝不适用于当前目标的候选。真实跨任务上下文影响待测。 |
| 撤回、覆盖、迟到与优先级 | Strict 验证结果须匹配完整绑定和时限。撤回取消对应任务，迟到或重复结果无法复活 Claim。更强的已采信界覆盖较弱界，撤回后可恢复仍有效的旧界。队列是有界 FIFO，强度、证明难度和时限没有优先级。撤回掉的排队项仍占队列位置直到出队，队满时新 Claim 可能立即收到工程错误。与 Baseline 的原生 unbounded 结论发生冲突时，Controller 目前按已有冲突规则撤销相关 Adaptive 界，其中可包含 Lean 已证明的界。 |
| 精确导出 | GMP 精确路径覆盖固定列与自由格式 MPS、压缩输入、十进制及指数、目标方向与偏移、`RANGES`、常用线性变量域及整数 marker。多个 RHS/RANGES/BOUNDS 向量、半连续或无法识别的扩展会明确失败。历史文件是否落在支持范围内需逐件实测。系数按精确有理数保存，Claim 界仍来自 `f64` 并被解释为对应的精确二进制有理数。若真正的紧界为 `0.1`，提交的二进制浮点数略大于 `1/10`，严格证明可能得到反例。这是数值编码差异。 |

证据入口包括 [终止逻辑](../../crates/rift-core/src/controller/decision.rs)、[证明生命周期](../../crates/rift-core/src/controller/proof.rs)、[异步工作队列](../../crates/rift/src/proof/service.rs)、[Proof Agent 会话](../../crates/rift/src/agent/proof.rs)、[精确导出](../../crates/rift-core/miplib/mpsinput.cpp) 和 [MVP 验收记录](../../docs/proof-agent-validation.md)。
