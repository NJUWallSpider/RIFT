# RIFT 中的 Lean 核验

Adaptive 负责求解、选择数学表示和编写证明。Controller 固定原始 MPS、优化方向、声明类型和十进制数值，独立核验后决定是否接受。没有单独的 Proof Agent、VERIFT 依赖或绑定语言。

## 安装

```sh
rift setup
rift doctor
```

默认安装需要 Python 3.10+、Git 和 elan。RIFT 使用 Lean 4.36.0 和 [锁定的 Mathlib 及传递依赖](lake-manifest.json)，执行完整的 `lake exe cache get`。首次安装需要网络和足够的磁盘空间。公共模块、原生静态库、`InspectMPS`、`Export` 和编辑快照按版本安装，供所有会话只读使用。重复运行会跳过完整的安装。只需传统求解依赖时，使用 `rift setup --no-lean`。该选项不会删除已有的 Lean 环境。

Linux 正式核验需要可创建用户命名空间的 Bubblewrap、libseccomp 和 which，macOS 使用 sandbox-exec。求解过程中不下载证明依赖。缺少 Lean 时仍可提交原始变量赋值。

可以继续使用宿主指定的 `RIFT_LEAN_PREFIX` 和 `RIFT_MATHLIB`（用冒号分隔的可信 Lean 库目录）。若安装时指定外部 Mathlib，应当提供完整、锁定版本的 Lake 包目录。仅有部分库的旧环境仍可使用原有基础语义及宿主的 `native_decide` 路径。删除这两个环境变量即可使用 RIFT 管理的版本。

## 一次正式提交

在 Adaptive 工作区建立 `myproof`。例如要证明最小化问题的下界 4，可以按以下顺序操作。

```sh
# 可选。写完 Native.lean 即可启动，无须等待 Solution.lean
rift proof native myproof
rift proof prepare myproof --kind bound --value 4 --out draft
cat draft/base/Generated.lean

# 写好 Solution.lean 后可以随时检查
lean myproof/Solution.lean

# 正式提交，返回任务 ID
rift proof verify myproof
rift proof status <id>
```

- `prepare` 在宿主构建正式目标依赖，在 `myproof/.rift` 记录草稿信息。在线方向由 Controller 决定。改动 Native 或 Fact 后重新运行相同的准备命令。省略 `--out` 也可使用编辑包装器。准备不会自动执行 Native 检查。
- `verify` 自动打包并提交，直接由 Controller 核验。也可显式传 `--kind` 和 `--value`。目标可选 `bound`、`optimal`、`infeasible`、`unbounded`，后两者省略数值。异步返回的 `pending` 表示已入队，`accepted` 表示正式声明被接受。用 `--wait` 同步等待。无需再执行 report。
- `status` 对 Native 和正式提交都适用。Native 的 `completed` 只确认计算前提。数学推导、其他前提和原问题目标仍须独立核验。Agent 退出命令后任务由宿主持有，整个会话结束时取消未完成任务。
- 精确最优性证明仍须提供可交付的原变量赋值，通过 `rift report solution` 交给 MIPLIB Checker，或使用已有 incumbent。确认结果时可核对 events.jsonl 中的正式目标、信任等级和收据。

## 编写证明

`Solution.lean` 导入 `Generated` 并证明 `theorem RiftProof.goal : Contract`。查看生成文件中的正式目标，证明各前提如何推出冻结原件上的结论。目标值从十进制文本构造有理数，优化界与 gap 的显示沿用有限浮点表示。

公共环境 [RiftPrelude](RiftPrelude.lean) 包含 Finset 求和、linarith、norm_num、ring、positivity 和 field_simp。可追加任意已安装的 Mathlib 模块，包括 `import Mathlib`。查找当前版本的准确定义可用 `rg 'sum_le_sum' "$RIFT_MATHLIB_SRC/Mathlib"`、`#check`、`#print`、`exact?` 和 `apply?`。

Adaptive 的 `lean Test.lean` 对无导入的临时文件使用公共环境。准备后的 `lean myproof/Solution.lean` 自动定位只读目标并尝试交替使用两份增量快照。额外编译参数走原生 Lean。快照不可用时退回普通检查。正式核验不使用 Agent 目录中的快照、收据、编译产物或可执行文件。

## 三条路径

| 模式上限 | 证据 | 新增信任 |
|---|---|---|
| `kernel` | Solution.lean | 固定语义、宿主、比较器、内核和三条标准公理 |
| `native` | 可选 Native.lean | Lean 原生编译器、运行时及受控计算结果 |
| `solver`（默认） | 可选 facts.json | 宿主数值求解器与模型转换 |

用宿主的 `RIFT_PROOF_MODE` 限制在线能力。最终收据使用提交实际依赖的最高等级。

`Native.lean` 仅接收普通 `def`，并定义 `check : String → Bool`。只允许受控的 Std 与 RiftMPS 计算，不能导入模块、运行命令、添加属性或引入公理。宿主检查定义后，从同一模块生成数学证明依赖与计算程序，通过 `leanc -O3` 链接预编译解析器，在独立沙箱中检查冻结原件。`Solution.lean` 中直接使用 `native_decide` 不会得到授权。

同一会话内，修改 Solution、目标界或 Solver Fact 不会使相同 Native 计算失效。更换 Native 源码或输入后重新执行。只有成功结果可复用。失败或取消后可重试。预算允许时，原生计算和事实核验与数学证明并行，正式数学证明同一时间只有一个。收据中的 `stages`、`native`、`facts` 记录耗时和命中情况。

## 离线重放与兼容性

```sh
rift proof pack proof/examples/first > proof.json
rift proof verify proof.json --offline --model examples/first.mps --kind optimal --value 4
```

会话外的 verify 默认离线重放。离线时显式提供原件和目标，最大化使用 `--sense max`，可用 `--mode` 指定上限。支持 MPS 和 MPS.GZ，解压后最多 512 MiB。证明包最多 64 MiB。包只包含源码与数据，不接受自报的计算结论。

旧的 `rift report bound --value 4 --evidence proof.json` 及 `infeasible`、`unbounded` 接口继续有效。对应 `optimal` 时还需 `--prove-optimal`。同一份证明只需选择一个提交入口。

## Solver Broker

在一次 `rift solve` 中，Adaptive 可以复用自己已经完成的搜索。默认启用 `solver`，可用后端受 `--agent-backends` 限制。`kernel` 和 `native` 模式关闭 Broker。在线 Worker 使用本次运行安装的只读依赖，以隔离模式启动并跳过 Python 启动钩子。

### 探索与证明

在 Adaptive 的 Python 环境中直接调用求解器。下面用一个简单的整数模型演示如何保存事实。

```python
import json
from pathlib import Path
from ortools.sat.python import cp_model

m = cp_model.CpModel()
x = m.new_int_var(0, 2, "x")
m.add(x >= 3)
s = cp_model.CpSolver()
assert s.solve(m) == cp_model.INFEASIBLE
assert s.rift_fact_ids, s.rift_fallback_reason
Path("myproof").mkdir(exist_ok=True)
Path("myproof/facts.json").write_text(json.dumps(
    [{"fact_id": fid} for fid in s.rift_fact_ids]))
```

运行 `rift proof prepare myproof --kind bound --value 4 --out draft` 后，在 `draft/base/Generated.lean` 中查看 `aux0` 和 `Contract`。示例只演示取回事实。Agent 需要另外证明原始模型的每个反例会导出辅助模型的可行解。顺序与 `facts.json` 一致，最多 64 项。用 `rift proof pack myproof` 在本次会话内将快照嵌入证明包。

| Python 入口 | 可用的 Lean 前提 |
| --- | --- |
| `CpSolver.solve`、`Solve` 的可行性搜索 | `Rift.CP.infeasible auxN` |
| `Highs.run`、`solve`、`optimize`、`minimize`、`maximize` | `auxN.infeasible` 或 `auxN.bound b` |

CP-SAT 支持整数域、线性和布尔约束、条件约束、可选区间、NoOverlap、NoOverlap2D、Cumulative 和 AllDifferent。约束顺序和区间引用保持不变，定义见 [RiftCP.lean](RiftCP.lean)。HiGHS 支持线性 LP/MIP，保留目标方向和常数，按 binary64 的实际值生成有理数。MIP 可使用求解器已给出的有限对偶界，纯 LP 仅在最优时采用其目标值。该路径直接信任求解器及其数值行为。原始 MPS 的十进制数值与浮点模型可能不同，Lean 仍须检查二者的关系。

两个 Hook 均提供 `rift_task_id`、`rift_fact_ids`、`rift_cache_hit` 和 `rift_fallback_reason`。相同请求共享正在运行的搜索并复用成功响应，包括解和统计。修改随机种子等参数会触发新搜索，已有事实仍可用于证明。更强的同方向界可以支持较弱的界。失败和未决搜索可重试。使用回调、非零 CP-SAT 目标、HiGHS 异步调用、显式热启动、QP、多目标或不支持的选项时，调用回退到本地，不产生受信任的事实。HiGHS 远程响应覆盖常用的解、数值、状态和统计查询，未传输求解器内部基状态。

用 `rift broker list` 查找任务（每页 256 条，用 `--offset` 翻页），`rift broker result TASK` 查询状态和 `fact_refs`（加 `--full` 取完整求解响应），`rift broker model TASK` 和 `rift broker fact FACT` 获取模型及事实快照。用 `rift broker submit request.json` 异步提交与 `model TASK` 相同格式的 JSON。CP-SAT 的 `model` 可使用 CpModelProto 文本，HiGHS 的 `model` 使用 `cols`、`rows`、`offset`、`maximize`。每列为 `[整数标志,下界,上界,成本]`，每行为 `[下界,上界,[[列号,系数],...]]`。列号从零开始，缺失边界用 `null`。

旧写法 `[{"backend":"cp-sat","mps":"@original"}]` 仍然可用，也可以指定 `highs` 或辅助 MPS 全文。对应前提为 `Rift.onInput auxN Rift.MPS.infeasible`。CP-SAT 要求有界整数域，按行精确缩放。HiGHS 要求这些 MPS 系数能精确转成双精度。

### 离线重放

缓存仅在单次求解内有效。在线核验只采信宿主私有记录或重算结果。离线 CLI 根据包内数据重新求解，不接受自报结果。为离线 CLI 配置含以下两个固定版本的可信 Python 环境即可。

```sh
uv venv proof/.venv
uv pip install --python proof/.venv/bin/python highspy==1.16.0 ortools==9.15.6755
export RIFT_SOLVER_PYTHON="$PWD/proof/.venv/bin/python"
rift proof verify proof/examples/solver --kind infeasible --model proof/examples/solver/model.mps
```

## 可信边界

[RiftMPS.lean](RiftMPS.lean) 处理空白分词的线性 MPS，支持 N/L/G/E、OBJSENSE、OBJNAME、INTORG/INTEND、单组 RHS/RANGES/BOUNDS、常用界类型和精确有理数。列顺序按首次出现，目标常数为目标行 RHS 的相反数。缺少目标行、字段内含空格的定宽名称、重复矩阵项、多个向量、SOS、半连续及二次扩展不在当前支持范围。解析器定义了本版本接受的输入语义，尚未证明符合所有 MPS 方言或与 MIPLIB Checker 完全一致。

[RiftModel.lean](RiftModel.lean) 以实数赋值和存在整数的谓词定义可行性。每个目标都要求原件成功解析，最大化的全局界自动采用上界。宿主总是重新构建原件、定义和命题，独立导出题目与解答的 Lean 声明。固定比较器检查定理类型、传递依赖和公理，再由内核重放。题目模块中的占位符只供比较定理类型使用，解答禁止 `sorry`。Linux 下整个编译、导出和比较过程分别由外部 bubblewrap 隔离，比较器使用预导出的输入并关闭自身的嵌套沙箱。写权限限于各自构建目录和临时目录。此实现尚未做独立安全审计。

## 回归测试

```sh
cargo test --locked -p rift-core
cargo test --locked -p rift --bin rift controller_closes_after_independent_lean_replay -- --ignored
(cd proof && LEAN_PATH=. lean -o RiftMPS.olean RiftMPS.lean && LEAN_PATH=. lean tests/Parser.lean)
(cd proof && LEAN_PATH=. lean -o RiftCP.olean RiftCP.lean && LEAN_PATH=. lean tests/CP.lean)
cargo test --locked -p rift --bin rift solver_hooks_and_replay -- --ignored --nocapture
# 设置 RIFT_TEST_SNOWY_MPS 为 neos-4338804-snowy.mps.gz 的绝对路径后运行
cargo test --locked -p rift --bin rift snowy_broker_reuse -- --ignored --nocapture
cargo test --locked -p rift --bin rift online_proof_tasks_and_controller -- --ignored --nocapture
python3 proof/tests/replay.py
# 提供已安装的 RIFT_LEAN_LIB、RIFT_LEAN_PREFIX、RIFT_MATHLIB 环境，记录首轮和仅改证明后的耗时
python3 proof/tests/performance.py /path/to/neos-4763324-toguru.mps.gz
```

重放测试需要预先构建调试版 `rift` 并设置两种求解器的 Python 环境。它还覆盖改动输入、极小数值差异、伪造公理、错误命题和不可用的辅助事实。

### 真实算例回归记录

以下为 Lean 4.36.0、Mathlib fc4f59e 的单次观测。每格给出首次核验和只改 `Solution.lean` 后再次核验的数值。首次使用空会话缓存，含目标构建、Native 编译执行和独立内核重放，公共库已安装。机器上还有其他测试运行，文件系统缓存未清空，这些时间用于检查复用效果。

| 环境 | 模型 | 用时（秒） | CPU（秒） | 峰值 RSS（MiB） |
|---|---|---:|---:|---:|
| macOS arm64 | milo-v12-6-r2-40-1 | 22.13 → 11.01 | 17.31 → 10.45 | 2068 → 1894 |
| macOS arm64 | neos-4763324-toguru | 50.14 → 18.52 | 50.42 → 17.50 | 2036 → 2018 |
| macOS arm64 | rmatr200-p5 | 150.43 → 17.55 | 162.10 → 16.82 | 2033 → 2048 |
| macOS arm64 | neos-4338804-snowy | 19.93 → 10.20 | 17.79 → 9.99 | 2078 → 2093 |
| Linux x86_64 (V100) | milo-v12-6-r2-40-1 | 34.21 → 25.06 | 37.06 → 24.64 | 2242 → 2231 |
| Linux x86_64 (V100) | neos-4763324-toguru | 33.10 → 27.60 | 39.16 → 27.10 | 2264 → 2264 |
| Linux x86_64 (V100) | rmatr200-p5 | 249.95 → 28.94 | 282.77 → 28.51 | 2247 → 2240 |
| Linux x86_64 (V100) | neos-4338804-snowy | 32.67 → 24.43 | 35.72 → 23.96 | 2231 → 2227 |

- `performance.py` 模拟宿主的会话缓存，在私有临时目录内直接执行核验器。每次都重新编译数学证明、导出和内核重放。八组测试第二次均命中目标、Challenge 导出和 Native 结果，新增 Native 执行次数为零。面向用户的 `rift proof verify --offline` 始终独立重算。
- 这些数学证明只验证原模型目标值非负。rmatr200-p5 额外使用本地枚举定义和数据运行 `checkFive`，这份算例专用证明目录需用第二个位置参数传入。仅用默认示例会跳过长枚举。上述计时不代表求出或证明最优值所需的时间。
- macOS 用 wait4 计量。Linux 每 100 毫秒采样进程树，CPU 为各进程累计时间之和，短进程可能漏计。峰值为单进程最大 RSS，未叠加共享页。
- 独立的 `snowy_broker_reuse` 在两个平台均取得七个 CP-SAT 不可行事实，证明准备阶段命中 7/7，新增求解调用为零。该测试单独覆盖 Solver 复用，未计入上表。
