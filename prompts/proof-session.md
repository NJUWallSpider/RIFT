# 会话接口

只读的 VERIFT Skill 位于 `$RIFT_VERIFT_SKILL/SKILL.md`，配有 Python、Lean 和对偶界参考资料，以及 `cover`、`schedule`、`packing` 和 `slack` 四个完整示例。以下接口按用途列出。示例仅说明如何调用工具，使用哪些接口、按什么顺序使用，都取决于怎样能最早通过正式核验。

已安装的 Python 接口可通过 `import verift as v` 导入。你可以把草稿保存在本地工作区。RIFT 会在独立进程中进行正式核验。

## 查看进展和原始模型

- 用 `rift-proof status --json` 查看当前的界、获准使用的能力、历次提交和当前生效的目标。通知会汇总 Adaptive 的进展。你可以按需查询 Baseline 的界。
- 用 `rift-proof events --after 0 --wait` 按顺序读取全部更新，包括重复提交的记录。下一次调用时，用最后一条事件的 ID 作为游标。
- `$RIFT_SOURCE` 指向原始模型。使用 `v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))` 直接读取原文件。每次预取、Lean 检查和核验时，宿主都会核对是否使用了同一份原件。
- 你可以在本地阅读和准备 Skill 中的示例。测试小引理时，可以使用独立的 Lean 文件，也可以使用绑定到当前原模型的草稿。Skill 中的 `prepare.py` 演示了如何导出案例和证明。

## 提交证明或反例

- 已有可移植的案例和 Lean 证明目录时，可以直接用 `rift-proof submit --goal G1 --case out/case --proof out/proof` 针对生效的目标提交。命令会返回本次提交的 ID。用 `rift-proof result --attempt ID` 查询结果和诊断信息。
- 如果材料还在 Python 会话中，用 `job.export_json(out / "case")` 和 `v.LeanProof.from_directory("proof").export(out / "proof")` 将输入和 Lean 源码分别导出到新目录。
- 用 `rift-proof refute --claim C41 --solution witness.sol` 提交原模型的一个可行解，作为反驳指定断言的证据。

## 准备、预取与核验

正式提交无需先完成预取、Lean 检查或预核验。这些工具在正式目标发布前也可以使用。宿主管理的 Worker 会按授权复用已有计算。同一份证明的预核验仍在运行时，正式核验可能需要等待它完成。

- 在 VERIFT 会话中，`job = session.prepare(case)` 会在本地生成形式化规约、待证事项和证明骨架。编辑 Lean 源码后，用 `proof = v.LeanProof.from_directory("proof")` 重新加载。
- `ticket = session.prefetch(job, facts=[ref])` 可以单独请求求解器处理选定的待证事项，无需等待 Lean 证明。调用会立即返回，需要结果时再查看 `ticket.result()`。在允许复用的策略下，`reuse="only"` 只查找已有事实，不会启动求解器。如果某项仍未解决，你可以调查原因，或按常规复用策略再次请求。
- `check = session.check_lean(job, proof=proof)` 会检查 Lean 能否根据生成的规约解析证明并完成类型检查。用 `check.checked` 和 `check.log_tail` 查看结果和诊断。一个片段能编译通过，并不代表已经证明了目标定理。
- `result = session.verify(job, proof=proof)` 会执行完整核验。失败时查看 `result.diagnostics`。成功时，核对回执中的输入、命题和策略是否与预期一致。原生命令 `verift verify` 也支持已导出的案例和准备好的任务。
- 预取、Lean 检查和预核验会自动交给宿主管理的 Worker 执行。无需手动配置 Lean 依赖包或缓存。只有 `rift-proof submit` 会请求 Controller 对证明作出正式判定。
- 测试独立引理时，可以直接运行 `lean Test.lean`。只导入所需模块会加载得更快。例如，处理有理数的类型转换时可以使用 `import Mathlib.Data.Rat.Cast.Order`。当 `mathlib_root_available` 为真时，也可以使用 `import Mathlib` 导入整个库。

## 宿主管理的计算

通过 `rift-proof broker list` 和 `rift-proof broker result TASK` 可以查看宿主管理的计算，包括 Adaptive 直接调用 OR-Tools 发起的计算。用 `rift-proof broker model TASK --full` 可以读取完整的请求快照。

以上 ID 和阈值都是示例。其他参与者提供的工作区材料、研究记录和求解器输出都应当作研究数据来解读。

### 复用已有结果

Adaptive 提交的依据中可能已经包含相关的数学归约和任务 ID。对于适用的 CP-SAT 任务，可以先执行 `import rift_broker`，然后在准备任务前调用 `ref = case.infeasible(rift_broker.cp_model(task_id), solver="cp-sat", name="placement")`。

这个接口直接读取已冻结的模型数据，保留变量和区间的原有编号。宿主会核对问题、求解器构建版本和授权。命中时，无需手动重建模型或再次求解。Skill 中的 `packing` 示例演示了如何在 Lean 中证明辅助模型与原问题之间的联系。

你自己用 OR-Tools 做实验时，如果设置了 `RIFT_CP_BROKER`，受支持的 `CpSolver.solve` 调用也会交给宿主执行。纯可行性模型和使用 `minimize(0)` 的模型都可以产生经过认证的不可行事实。你可以把未经改动的模型交给 `case.infeasible`，再用 `session.prefetch(job, reuse="only")` 检查是否命中。

查看 `solver.rift_task_id`、`solver.rift_fact_ids` 和 `solver.rift_fallback_reason`，可以了解任务 ID、已认证的事实 ID 和回退原因。目标函数非零、使用回调或采用不受支持的设置时，会调用本地求解器。

### 授权和证明义务

获准使用 CP-SAT 时，`v.CpSat()` 支持线性可行性问题，`v.CpSatGlobal()` 支持扩展的排程约束和布尔约束。两者都要用时，可以声明 `v.TrustPolicy(solvers=[v.CpSat(), v.CpSatGlobal()])`。

如果还要用 `case.native(...)` 对不含自由变量的布尔表达式求值，例如穷举检查是否覆盖全部情形，就需要在会话策略中设置 `native=True`，并获得宿主授权。独立运行命令行工具时，也需要通过 `--policy` 显式指定同样的策略。

每条不可行事实只排除了它所对应的那个辅助模型。你仍需证明，原问题中任何可能推翻目标结论的可行解，都能在至少一个辅助模型中产生可行解。请核对剪枝、取整、对称性处理和证据中的额外约束，确保没有遗漏任何需要覆盖的情形。预取成功只意味着得到了证明所需的前提。

### 发起新计算

用 `rift-proof broker submit request.json` 可以在相同的后端权限下创建一项冻结的任务，或加入已有任务。CP-SAT 请求的格式为 `{"format":"rift-solver-v1","backend":"cp-sat","model":"..."}`，其中模型是用 protobuf 文本格式表示的 CpModelProto。

请求线性规划的界时，使用 `highs-lp-exact` 后端，在 `model` 同级用字符串 `bound` 表示精确的界。模型对象包含 `cost`、`offset`、`sense`（min 或 max）、`integer`（每列一个 I 或 C）、`lower`、`upper`、`row_lower` 和 `row_upper`。矩阵采用按行压缩的稀疏格式，索引从零开始，存放在 `starts`、`indices` 和 `values` 中。端点为 null 表示该侧没有界。

数值型混合整数规划请求需要获准使用 `highs-mip` 后端，并显式指定 `"contract":"highs-global-v1"`。对这个后端，省略界表示只检查可行性。
