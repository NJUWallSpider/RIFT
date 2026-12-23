# RIFT

**在求解过程中设计算法的混合整数规划工具**

RIFT 并行运行原生求解器 Baseline 和一个自适应求解 Agent。默认情况下，Adaptive 可直接使用授权工具探索，用 Lean 证明全局界、不可行或无界。宿主常驻的 Lean 进程独立重放证明。默认启用的只读 Observer 汇报求解、绑定和证明进展，可用 `--no-observer` 关闭。

参阅 [Agent API 速查与示例](lean/agent/README.md)，了解如何独立证明、使用求解器前提，或将松弛模型的界传回原问题。

HiGHS 1.16.1 求解混合整数模型时，Controller 默认把通过核验且刷新全局最好目标值的 Adaptive 解注入正在运行的 Baseline，供其剪枝。单次关闭用 `--no-inject-solutions`，长期关闭可在配置文件的 `[solver]` 下设置 `inject_solutions = false`。

> [!IMPORTANT]
> 模型内容和工具输出可能进入远端模型上下文。`--network off` 限制工具访问公网并关闭网页搜索。Codex 仍需连接远端模型服务。`baseline-only` 只限制 Adaptive 可用的求解器。

## 开始使用

发行包面向 Apple Silicon 上的 macOS 15+ 和 x86-64 上的 Ubuntu 24.04。安装 uv 0.13.12、Git 和 elan，解压发行包并将其 `bin/` 加入 `PATH`。首次使用时在解压目录运行以下命令。`rift setup` 会准备一套包含 `highspy` 的共享 Python 环境、构建 Lean 库并验证模型原生编译。升级后请重新运行 `rift setup`。每次求解直接复用已安装的包。

```sh
rift setup
rift login
rift solve examples/first.mps
```

示例的最优目标值为 **4**。另一个示例 `examples/demand.mps` 放宽了变量域，最优目标值为 **3**。两个样例都附有 [Lean 模型与运行方法](docs/modeling.md)。自己的模型也可直接传入 `.mps` 或 `.mps.gz` 文件。[安装指南](docs/installation.md) · [结果语义](docs/result-semantics.md)

默认两路平分可用线程。用 `--threads 4` 给两路各分配 4 个线程，或用 `--baseline-threads 2 --adaptive-threads 6` 分别指定。Linux 上非对称分配需要 cgroup v2 授权，参见[启动示例和资源限制](docs/configuration.md#cpu-and-memory-limits)。

## 关闭形式化验证做对照

```sh
rift solve examples/first.mps --no-verify
```

该模式沿用 v0.1 对 Agent 数学报告的采纳规则。RIFT 跳过 Lean 准备、模型绑定和证明重放。候选解仍须通过 MIPLIB Checker。Adaptive 报告的全局界与已核验解达到目标 Gap，或其不可行、无界报告通过冲突检查后，控制器可直接结束。Baseline 的终止规则和解注入设置保持不变。

按 `result.json` 的 `no_verify` 分组。由 Agent 数学报告结束时，`termination.trust` 为 `agent_reported`。这类结果需要单独复核。

## 默认模式的证明验收与停机

Adaptive 必须在工作区内执行 `rift model bind --module BaseModel --decl baseModel`，宿主固定本次源码快照、重编译依赖并用精确有理数核对列域、行、目标和偏移。用 `rift status --json` 确认当前版本的 `binding.status` 为 `passed` 后才能提交证明。

Baseline 自己的对偶界与任一路径的最佳已核验解达到相对 Gap 要求，或 Baseline 给出一致的不可行、无界结论时，控制器直接结束，记为 `solver_reported`。即使 Replay 正在进行，也无需等待。

Adaptive 随时报告进展，数学报告标为 `agent_reported`。条件满足后控制器自动派发目标。Adaptive 用 `rift proof finish ./olean` 提交编译产物，验收失败可修正重提。只有当前目标通过独立 Replay 后，Adaptive 才能以 `lean_replayed` 结束求解。`result.json` 的 `proof` 记录目标、快照、耗时和依赖，`proof_finished_ms` 记录通过时间。

Replay 核对证明中的 `baseModel`、所属模块和依赖定义是否与通过绑定的版本一致。改动原模型或数据后须重新绑定。只改证明可以复用绑定。若 `solution` 有求解器前提，RIFT 会用本次会话中由主机管理的 HiGHS 或 CP-SAT 求解记录逐一核对。请查看 `proof.replay.solver_dependencies`。Replay 记录并信任 `native_decide`、`decide +native` 和 `bv_decide` 生成的计算公理，不独立重算。

## 实验与结果

论文原版在 MIPLIB 2017 Benchmark v2 的 240 例、单例 3,600 秒条件下，RIFT 有 **225** 例通过事后验收。对比结果使用相同的匿名化输入和本地资源限制，RIFT 额外使用远端模型推理。

使用结果时请查看 `relative_gap`、`termination.trust` 和 `dual_trust`，并按实际用途核查全局结论。[复现说明](docs/reproducibility.md) · [结果语义](docs/result-semantics.md)

## 引用

引用 RIFT 的方法或基准结果时，请引用 Bai、Hu 和 Chen 于 2026 年发布的论文。 [论文（arXiv:2612.10892）](https://arxiv.org/abs/2612.10892) · [BibTeX 引用指南](README.md#citation)

[英文首页与终端演示](README.md) · [配置](docs/configuration.md) · [参与贡献](CONTRIBUTING.md) · [Apache 2.0 许可证](LICENSE)
