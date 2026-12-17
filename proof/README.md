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

升级 NativeGate 或 RiftMPS 后，用新版 `rift setup` 重建公共模块。显式指定 `RIFT_LEAN_LIB` 时请指向对应版本的产物，核验器会拒绝与当前源码不一致的旧环境。

## 声明和证明

Adaptive 启动时可直接写 `import Instance`。只读的 `$RIFT_INSTANCE` 提供冻结原件 `original`、标准解析器和 MILP 数学语义。探索、编写引理和启动耗时计算都不需要目标。

```sh
lean Test.lean
rift proof native myproof    # 可选，只需 Native.lean
```

可行解仍用 `rift report solution candidate.sol` 提交给 MIPLIB Checker。全局声明无需证据文件，例如 `rift report bound --value 1000`。Controller 记录候选界，只有正式核验通过才能把它作为 Adaptive 的可信界。Baseline 仍可独立结案。

**数值目标只在候选 Gap 闭合时派发。** 最佳已检查可行值 p 可来自任一通道，候选界必须来自 Adaptive。两者到达顺序不限。最小化需要证明下界 p − ε|p|，最大化需要证明上界 p + ε|p|。例如最小化时 p 为 1000、相对 Gap 限制为 0.01%，申报 1000 后只需证明 999.9。p 为零时需要闭合到零。申报值和阈值按十进制比较。

轻微交叉的处理与正向 Gap 分开。令 P 为可行值，D 为申报界或证明界。对只在 Checker 容差内可行的解，若界越过可行值的幅度不超过 `max(1e-7, 1e-14 × max(|P|, |D|))`，交叉本身不会导致撤销。正式证明通过后可按零 Gap 结案，保留实际证明值。若存在恰好达到该值的严格可行解，优先交付该解。正向 Gap 仍必须满足设定限制。

Checker 用 GMP 输出精确目标值及变量界、约束行、整数性三类违反量是否全部为零。零违反的严格可行解可以精确反驳越界的声明，即使差距小于浮点容差。

同时只有一个目标。重复报告不会更换目标。若新可行解仅反驳原声明，原阈值仍适用。若严格可行解反驳阈值，Controller 会撤销旧目标并拒绝过期提交。没有可行解时，`rift report infeasible` 可触发不可行性证明。`rift report unbounded` 只记录声明，在线无界结案由 Baseline 确认。

收到 `proof_goal_issued` 后读取 `$RIFT_GOAL`，用 `rift status --json` 可查看 `proof_target`。在 `myproof/Solution.lean` 中编写证明。

```lean
import Goal

theorem solution : Goal := by
  -- 按需引入 Native 和 Solver 前提，再推导原始模型结论
  ...
```

```sh
lean myproof/Solution.lean
rift proof verify myproof
```

编辑检查和提交自动解析 `Solution.lean` 中的 `rift_fact` 引用和同目录的 `Native.lean`。用 `#print Goal` 查看命题。使用 Native 时，再用 `#print RiftClaim` 查看 Solver 前提和原问题结论。核验时宿主从冻结的提交和权威目标重新构建命题。直接提交也可以跳过编辑检查。在线无需填写目标数值、方向或模型。

默认异步返回任务 ID。`rift proof status <id>` 可查询 Native 或核验收据，`rift proof verify myproof --wait` 可同步等待。失败后允许修改证明并重试。成功后 Controller 直接更新状态。

公共环境 [RiftPrelude](RiftPrelude.lean) 包含 Finset 求和、linarith、norm_num、ring、positivity 和 field_simp。可追加任意已安装的 Mathlib 模块，包括 `import Mathlib`。查找当前版本的准确定义可用 `rg 'sum_le_sum' "$RIFT_MATHLIB_SRC/Mathlib"`、`#check`、`#print`、`exact?` 和 `apply?`。

Adaptive 的 `lean Test.lean` 对无导入的临时文件使用公共环境。`lean myproof/Solution.lean` 自动定位只读目标并尝试交替使用两份增量快照。额外编译参数走原生 Lean。快照不可用时退回普通检查。正式核验不使用 Agent 目录中的快照、收据、编译产物或可执行文件。

## 三条路径

| 模式上限 | 证据 | 新增信任 |
|---|---|---|
| `kernel` | Solution.lean | 固定语义、宿主、比较器、内核和三条标准公理 |
| `native` | 可选 Native.lean | Lean 原生编译器、运行时及受控计算结果 |
| `solver`（默认） | 可选 `rift_fact` 声明 | 宿主数值求解器与模型转换 |

用宿主的 `RIFT_PROOF_MODE` 限制在线能力。最终收据使用提交实际依赖的最高等级。

### Native 计算

在 `Native.lean` 中定义可执行的 `check : String → Bool`。宿主提供 `Computations` 命名空间。算法可以附带辅助引理，例如证明数组下标合法。

```lean
import Mathlib.Tactic.Linarith

lemma firstIndex (n : Nat) (h : 1 ≤ n) : 0 < n := by linarith

def first (a : Array Nat) (h : 1 ≤ a.size) : Nat :=
  a[0]'(firstIndex _ h)

def check (text : String) : Bool :=
  let a := #[text.length]
  decide (0 < first a (by simp [a]))
```

- 已加载 Init、Std 和 RiftMPS，辅助定理可用 `unfold` 展开解析器。可以按需导入宿主管理的 Mathlib 模块或整个 `Mathlib`。宿主将它们作为 `public meta import` 加载，供定理、证明策略及证明用 `noncomputable def` 使用。Lean 编译器检查可执行依赖，计算代码请使用自身定义、Init、Std 和 RiftMPS。
- 支持 `def`、`abbrev`、`structure`、`inductive`、`class`、`instance`、`theorem`、`lemma` 和可终止的 `mutual` 互递归。可用 `namespace`、`section`、`variable`、`open`、`where`、`termination_by`、`decreasing_by`。普通实例与 `@[simp]` 自动限制在对应命名空间内，解答可用 `open Computations` 或打开相应子命名空间来启用。还支持 `@[inline]`、`@[noinline]` 和派生 `DecidableEq`、`Repr`、`BEq`、`Hashable`、`Inhabited`、`Ord`。
- 策略不按名称逐项放行。可使用 `rw`、`cases`、`induction`、`omega`、`linarith`、`ring`、`aesop` 等。支持 `decide +kernel` 等布尔开关，限制可执行任意表达式的策略配置。`set_option` 只接受正整数的 `maxHeartbeats`、`maxRecDepth`、`synthInstance.maxHeartbeats` 和 `synthInstance.maxSize`。
- 可写 `#check`、`#print`。提前运行后可用 `rift proof status ID` 查看最近的诊断输出。调试执行放在单独的 `Test.lean` 中，使用 `lean Test.lean` 运行 `#eval`，其结果没有证明效力。

禁止自定义公理、`sorry`、`admit`、`unsafe`、`partial`、自定义语法和元程序、外部文件及实现替换。禁止自行使用 `native_decide`、`decide +native` 或 `bv_decide` 等引入额外计算信任的机制。`partial_fixpoint` 有数学语义，但允许不终止，暂不用于受控计算。

NativeGate 对新增声明做传递公理审计，并用内核重放数学定义和定理。Lean 为递归和归纳类型生成的运行时辅助实现仍属于编译器信任范围。宿主将原问题、方向、目标值与 Solver 前提单独编译为 `RiftClaim`，再构造 `Goal := Computations.check original = true → RiftClaim`。只有宿主从同一次编译取得的定义和原生程序才能配对使用。编译、运行和解答核验使用独立工作目录。内核重放检查推理，原生计算返回 `true` 仍依赖受信任的编译器与运行时。

同一会话内，修改 Solution、目标界或 Solver Fact 不会使相同 Native 计算失效。更换 Native 源码或输入后重新执行。只有成功结果可复用。失败或取消后可重试。预算允许时，原生计算和事实核验与数学证明并行，正式数学证明同一时间只有一个。收据中的 `stages`、`native`、`facts` 记录耗时和命中情况。`native` 还记录引擎、环境、输入、源码和编译产物的摘要。宿主只查询会话私有缓存，提交者提供的收据无效。

## 离线重放与兼容性

```sh
rift proof verify proof/examples/first --offline --model examples/first.mps --kind optimal --value 4
```

会话外的 verify 默认离线重放。离线时显式提供原件和目标，最大化使用 `--sense max`，可用 `--mode` 指定上限。支持 MPS 和 MPS.GZ，解压后最多 512 MiB。证明包最多 64 MiB。包只包含源码与数据，不接受自报的计算结论。

离线核验可直接接收源码目录或已冻结的 JSON 证明包。已导出的旧版 `Generated` / `RiftProof.goal` 证明包仍可独立重放。在线的目标类型、模型、方向和数值由 Controller 唯一确定。

## Solver Broker

在一次 `rift solve` 中，Adaptive 可以复用自己已经完成的搜索。默认启用 `solver`，可用后端受 `--agent-backends` 限制。`kernel` 和 `native` 模式关闭 Broker。在线 Worker 使用本次运行安装的只读依赖，以隔离模式启动并跳过 Python 启动钩子。

### 探索与证明

正常调用求解器即可。用 `s.rift_fact_ids` 查看本次产生的事实，或用 `rift broker result TASK` 找回 `fact_refs`。在 `Solution.lean` 中写完所有 import 后，按需要的顺序每行引用一个事实。下面的 ID 来自 HiGHS 求解[示例模型](examples/solver/model.mps)的不可行结论。

```lean
import Goal
rift_fact "8c390d6b15706b6cd9a9b9835be6231c37b82db53ab553de3c0cee499b98f969"

#print Goal
#print aux0
```

每条声明使用当前会话返回的完整事实 ID，最多 64 条，不可重复。模型依次命名为 `aux0`、`aux1` 等，前提顺序与声明一致。如有 Native 检查，它排在所有求解器前提之前。用 `intro` 引入前提，再证明它们如何推出原问题的结论。参见[完整证明](examples/solver/Solution.lean)。

| Python 入口 | 可用的 Lean 前提 |
| --- | --- |
| `CpSolver.solve`、`Solve` 的可行性搜索 | `Rift.CP.infeasible auxN` |
| `Highs.run`、`solve`、`optimize`、`minimize`、`maximize` | `auxN.infeasible` 或 `auxN.bound b` |

CP-SAT 支持整数域、线性和布尔约束、条件约束、可选区间、NoOverlap、NoOverlap2D、Cumulative 和 AllDifferent。约束顺序和区间引用保持不变，定义见 [RiftCP.lean](RiftCP.lean)。HiGHS 支持线性 LP/MIP，保留目标方向和常数，按 binary64 的实际值生成有理数。MIP 可使用求解器已给出的有限对偶界，纯 LP 仅在最优时采用其目标值。该路径直接信任求解器及其数值行为。原始 MPS 的十进制数值与浮点模型可能不同，Lean 仍须检查二者的关系。

两个 Hook 均提供 `rift_task_id`、`rift_fact_ids`、`rift_cache_hit` 和 `rift_fallback_reason`。相同请求共享正在运行的搜索并复用成功响应，包括解和统计。修改随机种子等参数会触发新搜索，已有事实仍可用于证明。更强的同方向界可以支持较弱的界。失败和未决搜索可重试。使用回调、非零 CP-SAT 目标、HiGHS 异步调用、显式热启动、QP、多目标或不支持的选项时，调用回退到本地，不产生受信任的事实。HiGHS 远程响应覆盖常用的解、数值、状态和统计查询，未传输求解器内部基状态。

用 `rift broker list` 查找任务（每页 256 条，用 `--offset` 翻页），`rift broker result TASK` 查询状态和 `fact_refs`（加 `--full` 取完整求解响应），`rift broker model TASK` 和 `rift broker fact FACT` 获取模型及事实快照。用 `rift broker submit request.json` 异步提交与 `model TASK` 相同格式的 JSON。CP-SAT 的 `model` 可使用 CpModelProto 文本，HiGHS 的 `model` 使用 `cols`、`rows`、`offset`、`maximize`。每列为 `[整数标志,下界,上界,成本]`，每行为 `[下界,上界,[[列号,系数],...]]`。列号从零开始，缺失边界用 `null`。

### 离线重放

含 `rift_fact` 的源码目录需要当前会话来解析 ID。正式提交时 RIFT 自动冻结模型与结论。会话结束后使用冻结的证明包独立重算，单独的 ID 无法充当证据。旧版已冻结的 MPS 证明包仍可重放。为离线 CLI 配置含以下两个固定版本的可信 Python 环境即可。

```sh
uv venv proof/.venv
uv pip install --python proof/.venv/bin/python highspy==1.16.0 ortools==9.15.6755
export RIFT_SOLVER_PYTHON="$PWD/proof/.venv/bin/python"
rift proof verify path/to/frozen-proof.json --offline --kind infeasible --model proof/examples/solver/model.mps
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
python3 proof/tests/native.py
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
