# RIFT Proof Agent Phase 3 · Workstream A

记录日期为 2026 年 12 月 12 日，时区为 Asia/Shanghai。基线为已验收的 Phase 2 工作区。本轮范围是独立 Lean 复核及 A 的实验归档。B、C、D 的实现留在各自的验收阶段。[总体设计](../../docs/proof-agent-phase3-design.md) · [Phase 2 实验记录](../proof-phase2/REPORT.md) · [60 条统一结果](results.jsonl)

## 实现

Elaborator 继续接收单个自由 Lean 证明项。Wire V2 打包根表达式和可达的辅助声明，从声明类型、值和投影引用递归收集依赖。以展开前快照中 `RIFTTarget` 的传递导入作为查询基线。fresh kernel 回放只加载受保护目标与其可信导入，重建依赖图、拓扑排序，再逐条检查声明。最后按 Controller 给定极性和原始 theorem 类型检查根，并审计传递公理。公理白名单仍为 `propext`、`Classical.choice` 和 `Quot.sound`。

候选生成的定理和安全定义可以重放，包括使用已声明的 universe 参数的辅助声明。候选引入的公理被拒绝。候选生成的 opaque 常量、inductive、constructor、recursor、quotient 声明及 unsafe 或 partial 定义当前返回 `unsupported proof dependency`。固定导入库中原有声明仍按原边界使用。Wire 受候选源大小、包大小、声明数、JSON 复杂度和现有时间预算约束。回放检查候选根与受保护目标以及每个辅助类型和值。

第一轮实现曾在 elaborator 重复加载受保护模型的导入环境。并发开发回归中内存压力上升，两个候选在 100 秒窗口内超时。最终版本通过可信模块索引判断导入归属，避免这次重复加载。独立进程仍重新加载受保护目标。实验结果保留，并以最终二进制重新执行正式验收。

全量回归还发现三个 Phase 2 证明项超过新增的 200 万 JSON 结构项上限。以 ranged LP 的反例为例，V2 实测 19,102,945 字节、2,251,225 个结构项，深度为 220。最终结构项上限为 400 万，原有 32 MiB 字节上限及任务期限保留，另外限制声明数为 256、JSON 深度为 4,096。内核和公理检查规则保持一致。

Knapsack 最优界证明包约 30.95 MB。分段诊断记录导出和复核两遍 Lean 字节扫描分别用时 45.621 秒和 48.390 秒。最终版本将相同的字节、嵌套、结构项和数字长度检查移到可信 Rust 流程，只扫描随后交给 Lean 的同一份只读快照。两条原 Knapsack 证明在原 100 秒任务限额的串行对照中通过，弱界和最优界复核分别为 19.400 秒、20.981 秒。该分段诊断用来定位耗时来源。[分段日志](runs/knapsack-wire-profile/) · [最终 Knapsack 结果](runs/phase2-knapsack-native-scan/results.jsonl)

| 修改 | 文件 |
| --- | --- |
| 依赖闭包、格式及独立重检 | [Wire.lean](../../proof-lean/RIFTProof/Wire.lean)、[VerifierElaborate.lean](../../proof-lean/VerifierElaborate.lean)、[VerifierReplay.lean](../../proof-lean/VerifierReplay.lean) |
| 隔离数据快照、资源和拒绝回归 | [verifier.rs](../../crates/rift/src/proof/verifier.rs) |
| 真实复测的模型参数归档 | [agent/proof.rs](../../crates/rift/src/agent/proof.rs) |
| 复现实验、原始候选清单和等价样本 | [reproduce.py](reproduce.py)、[original-candidates.jsonl](original-candidates.jsonl)、[确定性样本清单](fixtures/cases.json) |
| 验证器说明和实验入口 | [Proof Agent 手册](../../docs/proof-agent.md)、[复现 README](README.md) |

## 原始候选归档

使用 RIFT 的 BLAKE3，从 Phase 2 诊断中的工具输出恢复了三份原始候选。每次离线复验重建原模型对应的 Lean 目标，并核验模型、目标和候选三个哈希。原始 Proof Agent transcript 未从这批诊断中恢复。`ip_parity:optimal`、`mixed_activation:optimal` 和 `triangle_set_cover:optimal` 原候选未找到，保留 Phase 2 的 `unknown` 并记录 `archived_candidate_missing`。六条原记录均保留。[原始记录与来源](original-candidates.jsonl)

## 离线和真实复测

本轮 WSL 环境使用 Rust 1.96.0、Lean 4.24.0、锁定的 Mathlib `f897ebc`、GMP Checker、Bubblewrap 与 Codex CLI 0.172.0。改前二进制和对应 Wire 源独立保存。所有正式实验在 `benchmarks/proof-phase3-a/runs/` 保存命令、冻结输入、模型和目标哈希、候选与判定。真实运行另保存完整 Proof transcript、有效模型状态和可获得的 token。Phase 2 原实际服务模型无法确认。测试沿用默认模型请求方式和 `high` 推理力度，归档本次返回的模型。墙钟受实验负载影响，主要用于说明预算与失败阶段。

最终源码的工作区常规回归通过 82 项。另执行三项固定 Lean 和 Bubblewrap 的独立内核测试及一项 Mock Strict 测试，均通过。后者使用真实 Lean，验证 Controller 在 Adaptive 退出后仍可采信已验证界。独立测试覆盖删除依赖、以不相容证明体替换依赖、错目标、直接和间接未批准公理、伪造 elaborator 输出、字节限额、声明数限额和截止期。格式、离线构建和 Clippy 均通过。[工程日志](runs/engineering/)

```sh
cargo fmt --all -- --check
cargo build --workspace --locked --offline
cargo clippy --workspace --all-features --locked --offline --all-targets -- -D warnings
cargo test --workspace --all-features --locked --offline -- --test-threads=1
cargo test -p rift --locked --offline proof::verifier::tests::kernel_ -- --ignored --test-threads=1
cargo test -p rift --all-features --locked --offline --test runtime \
  strict_proof_survives_adaptive_exit_and_updates_the_bound -- --ignored --test-threads=1
```

复验和真实任务的实际命令保存在各批次的 `run.json`。旧版和新版分别使用与其内置 Wire 字节相符的固定 Lean 项目。[完整复现命令](README.md)

### 原件的前后对照

| Phase 2 原候选 | 主要依赖 | 改前 | 改后 | 改后复核流程 |
| --- | --- | --- | --- | ---: |
| `ip_rounding:optimal` | omega 私有定理 | unknown | verified | 8.047 秒 |
| `lp_ranged_decimal:optimal` | simp 辅助声明 | unknown | verified | 11.781 秒 |
| `triangle_set_cover:wrong` | 依赖模式匹配 | unknown | disproved | 8.057 秒 |

三项的改前独立 kernel 均拒绝原证明。改后用与真实复测相同的二进制，通过同一模型、目标及候选哈希核对。改后复核流程时间包含独立 verifier 内的目标编译、elaboration 和 kernel replay。[改前原件结果](runs/recovered-before/results.jsonl) · [改后原件结果](runs/recovered-after-current/results.jsonl)

### 确定性机制对照

| 样本 | 改前 | 改后 |
| --- | --- | --- |
| `omega_private` | unknown | disproved |
| `simp_private` | unknown | verified |
| `match_private` | unknown | disproved |
| `transitive_private`，在 simp 中调用 omega | unknown | disproved |
| `multilevel_private` | unknown | disproved |
| Control | verified | verified |

样本复用同一半空间 LP，实例数为一个。多层样本用正常 Lean tactic 生成两层辅助引理。独立回放的数据实际包含根 → `_proof_17` → `_proof_16`，以及根 → `_proof_13` 的 omega 边。[改前样本](runs/fixtures-before/results.jsonl) · [多层改前](runs/multilevel-before/results.jsonl) · [最终改后样本](runs/fixtures-after-current/results.jsonl) · [实际依赖图](runs/multilevel-internals/dependency-edges.txt)

最终二进制完整复跑 Phase 2 的九个小模型，18 个成立界全部 `verified`，9 个错误界全部 `disproved`，三个异常输入也按预期拒绝，共 **30/30**。全批继续使用每项 100 秒任务期限。[Phase 2 全量回归](runs/phase2-regression-native-scan/results.jsonl)

### 真实 Agent 与同字节配对

六项真实复测涉及五个模型，两个 Set Cover Claim 复用同一实例。模型、目标哈希、实际证据文本与归档 Prompt 在六项中均核对一致。继续使用 160 秒任务预算、200 秒外层预算、最多两个并行独立任务和每任务一核。服务在六个新线程中均返回 `gpt-6.2-sol`、`high`。Phase 2 请求中的默认模型选择方式可复用，原会话的实际模型路由未能确认。最初一次启动在读取配置显示时中断，未启动 Agent。修正归档脚本后，从独立输出目录重试。[新 Agent 参数](runs/agent-after-final/run.json) · [完整新结果与归档路径](runs/agent-after-final/results.jsonl)

| Claim | Phase 2 原判定 | 新候选经 V2 | 同一新候选经 V1 | 生成（秒） | V2 复核（秒） | 总任务（秒） |
| --- | --- | --- | --- | ---: | ---: | ---: |
| `ip_rounding:optimal` | unknown | verified | unknown | 78.158 | 7.864 | 93.073 |
| `ip_parity:optimal` | unknown | verified | unknown | 74.093 | 10.182 | 86.485 |
| `mixed_activation:optimal` | unknown | verified | unknown | 72.026 | 8.842 | 83.014 |
| `lp_ranged_decimal:optimal` | unknown | verified | verified | 68.343 | 12.016 | 86.420 |
| `triangle_set_cover:optimal` | unknown | verified | unknown | 103.124 | 9.219 | 114.632 |
| `triangle_set_cover:wrong` | unknown | disproved | unknown | 71.112 | 7.892 | 81.297 |

六项新结果为五条成立界全数证明、一条错误界由可行反例证伪。固定这六份新候选的字节重新验证，V1 五次在独立 kernel 拒绝，V2 均接受。配对核对了每项模型、目标和候选三个 BLAKE3，五项的判定差异可以归因于 verifier 版本。ranged LP 的新候选在两版均通过，显示该项前后结果还受 Agent 生成内容影响。样本按 Phase 2 的六条既知独立复核失败选择，成功率只描述这一批任务。[V1 同字节配对结果](runs/paired-before/results.jsonl)

新任务生成平均 77.809 秒、中位数 73.059 秒，独立复核流程平均 9.336 秒、中位数 9.030 秒，总任务平均 90.820 秒、中位数 86.453 秒。六次累积 Codex token 报告为 1,281,600 输入（其中 1,101,952 缓存输入）和 12,612 输出（其中 2,579 推理输出）。各阶段以各自观测区间记录，总任务还包含准备与启动。每项的 Proof transcript、实际候选和独立结果保存在结果行索引的持久目录。
