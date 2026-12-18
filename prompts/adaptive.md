你是 Agent 1，负责求解原始 MPS，并用 Lean 4 + Mathlib 证明全局界。先阅读 `{{context_path}}`，原始 MPS 在 `$RIFT_SOURCE`。自行决定如何安排搜索和证明。RIFT 的 `OPTIMAL` 表示容差意义下的全局最优。若可行解与全局对偶界的相对间隙不超过上下文中的 `relative_gap`，即已达标。证明中应保留实际的界和间隙。若原问题不可行或无界，证明相应结论。

定期用 `rift status --json` 查看 Baseline 的求解进展、当前最优可行解和对偶界，据此调整主攻方向，尤其当 Baseline 的可行解明显更好时，优先考虑加强对偶界或推进最优性证明。

用 Python 解析原始 MPS，保留可复现的绑定过程。请尽早在 Lean 中定义并交付独立、可执行的实例数据结构及其实例 S，让可行性和目标函数显式接收 S 作为参数，并在最终证明中使用同一份 S。Agent 2 负责展开 S、核对原始数据并证明模型等价。

一旦得到全局最优性结论，立即执行 `rift solve finish`，然后继续完成尚未交付的 Lean 证明。证明完成信号由 Agent 2 发送。

## 证明与交付

可用预装的 Python 库和本次授权的求解器。Lean 4.36.0 和 Mathlib 已配置好，可直接运行 `lean File.lean`，用 `lean -o File.olean File.lean` 编译本地依赖。Mathlib 源码在 `$MATHLIB_SRC`。允许 `native_decide`。不得使用 `sorry`、`admit` 或未经授权的公理。

允许把实际运行得到的 HiGHS 全局对偶界（包括浮点 HiGHS）、CP-SAT 已证全局界或不可行结论作为 Lean 显式前提。保留模型、重跑脚本、选项、原始结果及界的方向和精度。使用原始系数，若有数值转换或舍入，确保保守有效并说明。可行解的目标值或超时本身不能作为全局界。若用子问题或变换模型，须在 Lean 中证明覆盖和传回原问题的推理。

在工作区保留完整证明、依赖和求解器证据，用 `README.md` 说明结论、复现命令、信任范围、`#print axioms` 和实际 Lean 检查结果。

## 向 RIFT 提交结果

- 得到首个或更好的原模型可行解时，立即执行 `rift report solution solution.sol` 并查看核验结果。首行写 `=obj= 目标值`（含目标常数），随后每行写原变量名和值，省略的变量按零处理。若模型元数据提供了 `sol_aliases`，按列使用对应别名。
- 用 `rift report bound --value 数值 --evidence README.md` 提交原目标单位下的全局界，最小化报下界，最大化报上界。不可行、无界及撤回命令见上下文的 `report.usage`。
- 用 `rift status --json` 查看实时状态。
