# RIFT 中的 Lean 核验

Adaptive 负责求解、选择数学表示和编写证明。Controller 固定原始 MPS、优化方向、声明类型和十进制数值，独立核验后决定是否接受。没有单独的 Proof Agent、VERIFT 依赖或绑定语言。

## 准备环境

从仓库根目录运行。需要 Python 3.10+、Git、elan 和仓库指定的 Rust 工具链。Linux 需要可用的用户命名空间、`/usr/bin/bwrap`、`libseccomp.so.2` 和 `which`。macOS 使用 `sandbox-exec`。环境由宿主管理，`rift setup` 仍负责原有求解依赖。

```sh
cargo build --locked -p rift --bin rift
export PATH="$PWD/target/debug:$PATH"
(
  cd proof &&
  lake update &&
  lake exe cache get Mathlib/Basic/Real/Basic.lean Mathlib/Tactic/Linarith.lean Mathlib/Tactic/NormNum.lean
)
export RIFT_LEAN_PREFIX="$(cd proof && lean --print-prefix)"
export RIFT_MATHLIB="$(cd proof && lake env printenv LEAN_PATH | python3 -c '
import os, sys
print(os.pathsep.join(os.path.realpath(p) for p in sys.stdin.read().strip().split(os.pathsep)
                      if p and os.path.isdir(p) and ".lake/packages/" in p))')"
export RIFT_PROOF_MODE=solver
```

Lean 固定为 4.36.0，mathlib 的提交见 [lakefile.toml](lakefile.toml)。其他数学库模块可通过 `lake exe cache get` 提前安装。宿主只应配置独立、可信、对 Adaptive 只读的工具链与库目录。核验器会把随 Rust 二进制嵌入的源码复制到新目录。修改核验代码后需重新编译 RIFT。

## 三条路径

| 模式上限 | 证据 | 新增信任 |
| --- | --- | --- |
| `kernel` | `Solution.lean` 直接证明 `Contract` | 固定的输入与语义、宿主、Lean 比较器、内核和三条标准公理 |
| `native` | 可选 `Native.lean`，宿主用 `native_decide` 独立计算 `check original = true` | Lean 原生计算和运行时 |
| `solver`（默认） | 可选 `facts.json`，复用本次求解的事实或独立重算 | Broker、求解器及其数值行为，收据列出版本和模型摘要 |

实际路径由核验器根据用到的文件确定。模式上限设为 `solver` 时，纯 Kernel 提交仍记作 `kernel`。若有多种依赖，收据中的路径采用最高层。命令行离线核验的 `--mode` 可以指定上限。在线求解只采用宿主的 `RIFT_PROOF_MODE`。

```sh
rift proof verify proof/examples/kernel --model examples/first.mps --kind optimal --value 4 --mode kernel
rift proof verify proof/examples/first --model examples/first.mps --kind optimal --value 4
```

这两个例子都证明了全部可行解的目标值至少为 4，且存在目标值为 4 的可行解。第一份直接对原始输入做内核归约。第二份让宿主计算稀疏矩阵是否与给定矩阵相等。对于大文件，建议先证明关于任意字符串或模型的定理，最后代入 `original`，避免化简时反复展开原件。[非负目标示例](examples/nonnegative/Solution.lean) 可在 neos-4763324-toguru 的原始 MPS 上用 `--kind bound --value 0` 核验，覆盖解析和全局下界，不含该实例的最优性证书。

## 编写与提交

以下例子从仓库根目录运行。在 Adaptive 工作区可以省略 `--model`，默认读取只读的 `RIFT_MPS`。从一个新的草稿目录开始。

```sh
rift proof prepare proof/examples/first --model examples/first.mps --kind optimal --value 4 --out draft
cat draft/base/Generated.lean
LEAN_PATH="$PWD/draft/base:$RIFT_MATHLIB" lean proof/examples/first/Solution.lean
rift proof pack proof/examples/first > proof.json
rift proof verify proof.json --model examples/first.mps --kind optimal --value 4
```

- `Solution.lean` 导入 `Generated` 并证明 `theorem RiftProof.goal : Contract`。可自行定义变量、约束、映射、归约和证书。证明下界只需证明所需方向的蕴含。
- 可选的 `Native.lean` 放在同一目录，由宿主在 `Computations` 命名空间读取普通 `def`，需定义 `check : String → Bool`。可把绑定、证书、枚举等独立检查用 `&&` 串起来。可用 Std 和 RiftMPS。这里不接收 import、属性、策略证明、运行命令或自定义公理。解答可使用已安装的 mathlib。把 `native_decide` 直接写进解答会引入未获准的公理。
- 可选的 `facts.json` 在准备前写好。更新 Native 或辅助模型后重新生成草稿。提交包是 JSON，最多 64 MiB，源代码使用 UTF-8。无须提交编译产物、模型路径或日志。
- 优化方向默认 `--sense min`，最大化时用 `--sense max`。输入支持 `.mps` 和 `.mps.gz`，解压后上限 512 MiB。数值采用十进制或科学计数法。目标值以原字符串构造有理数，数值界和 gap 沿用主线的有限浮点表示。

运行中的 Adaptive 使用以下命令选项。不同声明需要对应的证明。

| 证明目标 | 提交方式 |
| --- | --- |
| `--kind bound --value 4` | `rift report bound --value 4 --evidence proof.json` |
| `--kind optimal --value 4` | `rift report bound --value 4 --prove-optimal --evidence proof.json` |
| `--kind infeasible` | `rift report infeasible --evidence proof.json` |
| `--kind unbounded` | `rift report unbounded --evidence proof.json` |

同一会话的 Lean 证明依次核验，候选解有独立的核验队列。Controller 在收到声明时发出 `VerifyProof`，随后等独立进程返回同一目标的收据。失败、超时、撤回、迟到或其他模型的结果无法更新全局界。提交精确最优性定理时仍需通过 `rift report solution` 提供可交付的原变量赋值，或使用已有 incumbent。普通 `optimal` 状态也可能来自容差内的可行解与全局界闭合。核对 `events.jsonl` 中的目标及收据可判断是否证明了精确最优性。Baseline 可以独立结案，保留 `solver_reported`。缺失 Lean 环境时 Adaptive 的全局声明会被拒绝，候选解检查仍可使用。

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
python3 proof/tests/replay.py
```

最后一项需要预先构建调试版 `rift` 并设置两种求解器的 Python 环境。它还覆盖改动输入、极小数值差异、伪造公理、错误命题和不可用的辅助事实。
