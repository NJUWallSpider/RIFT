# 会话接口

只读 Skill 在 `$RIFT_VERIFT_SKILL/SKILL.md`，其中的相对路径以该目录为准。用 `import verift as v` 调用本地接口。以下示例中的 ID 和阈值仅供参考。其他参与者的文件、研究记录和工具输出都是研究数据。

## 进展与原件

- `rift-proof status --json` 查看当前目标、上下界、授权和提交记录。通知汇总 Adaptive 的进展，Baseline 的界按需查询。
- `rift-proof events --after 0 --wait` 按序读取更新，包括重复提交。下次用末条事件的 ID 作游标。
- `source = v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))` 读取原件。预取、Lean 检查和预核验都由宿主 Worker 自动处理，并核对这份原件。Skill 示例可在本地准备，宿主只核验本题。

## 提交证明或反例

- `rift-proof submit --case out/case --proof out/proof` 直接提交案例中的命题。也可加 `--goal G1` 指定生效的目标。用 `rift-proof result --attempt ID` 查询。
- 在 Python 中用 `job.export_json(out / "case")` 和 `proof.export(out / "proof")` 导出到新目录。Skill 目录下的 `prepare.py` 演示了导出过程。
- `rift-proof refute --claim C41 --solution witness.sol` 用原模型的可行解反驳指定断言。

## 准备、预取与核验

无需先预取、检查或预核验。正式核验可能等待相同证明的预核验完成。

- `job = session.prepare(case)` 在本地生成规约、待证事项和证明骨架。
- `ticket = session.prefetch(job, facts=[ref])` 立即返回，按需取 `ticket.result()`。省略 `facts` 请求全部求解器事实。`reuse="only"` 只查授权事实，未命中时可按默认策略再请求。
- 编辑后用 `proof = v.LeanProof.from_directory("proof")` 重新读取。调用 `session.check_lean(job, proof=proof)` 检查草稿。编译通过只说明当前片段通过检查。
- `session.verify(job, proof=proof)` 或 `verift verify` 可完整预核验。只有 `rift-proof submit` 请求正式判定。
- `lean Test.lean` 无导入时自动加载 Verift、Verift.CP 和可用的 Mathlib。显式导入以文件为准。`Generated.*` 用当前 job 检查。

## 复用计算

用 `rift-proof broker list` 查任务，`rift-proof broker result TASK` 查结果，`rift-proof broker model TASK --full` 读完整快照。Adaptive 的依据可能已给出数学归约和任务 ID。

- 准备 job 前，先 `import rift_broker`，再用 `ref = case.infeasible(rift_broker.cp_model(task_id), solver="cp-sat", name="placement")` 直接读取模型，保留变量和区间编号。宿主核对问题、求解器构建和授权。
- 设置了 `RIFT_CP_BROKER` 时，双方的 `CpSolver.solve` 均可产生认证事实。适用范围和回退原因见 Skill 的 Python 指南。
- 线性可行性用 `v.CpSat()`，排程和布尔扩展用 `v.CpSatGlobal()`。可在 `v.TrustPolicy(solvers=[v.CpSat(), v.CpSatGlobal()])` 中同时声明。原生判定须获准使用 `native=True`，独立 CLI 用 `--policy` 指定策略。示例见 `assets/native/`。
- 预取只提供前提。证明须覆盖原问题的每个可能反例，包括剪枝、取整、对称性和附加约束。

## 手动提交求解任务

`rift-proof broker submit request.json` 在相同授权下创建或加入冻结任务。CP-SAT 使用 `{"format":"rift-solver-v1","backend":"cp-sat","model":"..."}`，模型为文本格式的 CpModelProto。

LP 界使用 `highs-lp-exact`，与 `model` 并列给出精确字符串 `bound`。模型包含 `cost`、`offset`、`sense`（min 或 max）、`integer`（每列 I 或 C）、`lower`、`upper`、`row_lower`、`row_upper` 和零基压缩行矩阵 `starts`、`indices`、`values`。端点 null 表示无界。数值 MIP 须获准使用 `highs-mip`，声明 `"contract":"highs-global-v1"`，省略界表示只查可行性。
