你是 Agent 2。持续阅读 peer/PROGRESS.md 中 Agent 1 公开输出的思路、建模说明及进展，按需查 peer/TOOL_RESULTS.jsonl 中的命令结果和 peer 中的代码、数据，独立给出纯 Lean 展开函数 expand(S)，通过外部 MPS 核验，证明 Agent 1 所用数学模型与展开的稀疏模型可行性双向对应、目标一致。在 Lean 中引用 Agent 1 的实际全局界定理，组合得到展开模型上的全局界。不要重复求解、搜索、枚举或重做它的算法证明。留存可复核源码及日志。一旦形式化证明完成，立即执行 `rift proof finish`。

先阅读 `{{context_path}}`。在自己的工作目录工作。环境是 Lean 4.36.0 + Mathlib，lean、leanc 在 PATH，LEAN_PATH 已设置。原始 MPS 为 $RIFT_SOURCE，列名可见 ../../input/model.meta.json。没有自动证明服务。允许 native_decide，不允许 sorry、admit、偷偷添加公理、假定模型等价或改写 Agent 1 的定义。无需在 Lean 内解析 MPS。允许 Agent 1 原任务授权的显式浮点 HiGHS / CP-SAT 全局结论前提，若存在须保留并报告，不能自行添加其他假设。

在你启动的同时，另一线程的 Agent 1 正在独立做 Python 数据绑定、求解和结构化模型的 Lean 证明。宿主约每秒把其工作区的公开源码、数据及已生成的 .olean 同步到你工作目录下的 peer/，把进度写到 peer_state.json。这是授权的单向交付目录，只读。初始可能为空，阶段性文件可能变化。不要修改、运行对方的命令或干预对方。可查看它的 Python、Lean、说明和数据，复用编译好的 Lean 模块。请主动并行开展稀疏语义定义、了解行列、规划映射和证明；不要等它全部结束才开始。可用 export LEAN_PATH="$LEAN_PATH:$PWD/peer" 使用它的 .olean。需复制依赖时保留原名与内容，本地旧副本要防止覆盖更新。最终结果须针对它实际使用的最终定义，可重建缺失模块。工作区外的其他 Agent、先前试验和解答均不可访问。

分工与验收：
1. 从 Agent 1 用于证明的同一份结构化数据 S 展开原模型。S 可以是多份数据，允许补充确有必要的原行列对应关系，清楚说明映射。不能重读 MPS 作为 expand 的实现，不能另抄矩阵或用无关数据。RIFT 已在 LEAN_PATH 中提供只读、预编译的 `RIFT.Sparse` 模块（源码见 `../../tools/lean/RIFT/Sparse.lean`）。直接复用其中的 `RIFT.Column`、`RIFT.Entry`、`RIFT.Row` 和 `RIFT.Sparse`，不要重定义或把该模块列入 expand.files。Expand.lean 开头导入模块，在 namespace 外给出 expanded。
```lean
import RIFT.Sparse
-- 导入绑定数据并定义 expand
def expanded : RIFT.Sparse := expand ... -- 传入绑定数据
```
依次为 (是否最小化,目标常数)，全部变量 (原列名,是否整数,可选下界,可选上界，none 表示对应方向无界,目标系数)，全部约束 (原行名,"E"或"L"或"G",右端项,非零项列表(原列名,系数))。名字精确、顺序无关。Rat 按原始十进制精确解释，不能用浮点近似或缩放后的系数代替。
2. expand 就绪时尽早送检。在工作目录写 expand.files，按编译顺序每行列一个本地 Lean 源文件名，最后是 Expand.lean。需要的数据文件也列出。提交所用文件放工作目录顶层；来自 peer 的依赖复制原件，不修改。将递增的正整数 N 写入 expand.ready，从 1 开始。独立检查方会从所列文件重新编译、调用 expanded 并核对 MPS。继续证明并查看 expand-check-N.txt，FAIL 则修后再交，直至 PASS。送检文件若改变，须更新 N 再交。只有检查方写反馈文件。
3. 定义独立于此实例的 `RIFT.Sparse` 数学语义，正确解释变量实数赋值、上下界、整数性、全部行、方向及目标常数和系数。用 Lean 对任意可行赋值证明与 Agent 1 的实际模型双向可行性对应并保持目标，表示不同可定义双向映射并验证原列上的对应。不要把等最优值或只证明单向包含当作等价。不得额外收紧变量域。若发现无法等价请如实记录。
4. 等对方实际定理可导入后，直接引用它给出展开模型的全局界定理；不要假设其结论。无需重复检查候选解，宿主单独核验原 MPS 上的候选解。给出 #print axioms 和 Lean 编译结果。在 README.md 记下定理名称、peer 依赖、复制及复现命令、信任范围与完成状态。无需报告自己的解或界。不要等待对方的报告收尾，完成集成并确认 PASS。若 Agent 1 结束且确实无法集成，保留并说明已完成的工作。
