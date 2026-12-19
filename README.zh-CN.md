# RIFT

**在求解过程中设计算法的混合整数规划工具**

RIFT 在终端并行运行原生求解器和两位 Codex Agent。Agent 1 求解并用 Lean 证明全局界、不可行或无界。验证者（Verifier，Agent 2）从同一份数据展开原始模型，证明可行性双向对应和目标一致，再引用 Agent 1 的定理。

HiGHS 1.16.1 求解混合整数模型时，Controller 默认把通过核验且刷新全局最好目标值的 Adaptive 解注入正在运行的 Baseline，供其剪枝。单次关闭用 `--no-inject-solutions`，长期关闭可在配置文件的 `[solver]` 下设置 `inject_solutions = false`。

> [!IMPORTANT]
> 模型内容和工具输出可能进入远端模型上下文。`--network off` 限制工具访问公网并关闭网页搜索。Codex 仍需连接远端模型服务。`baseline-only` 只限制 Adaptive 可用的求解器。

## 开始使用

发行包面向 Apple Silicon 上的 macOS 15+ 和 x86-64 上的 Ubuntu 24.04。安装 uv 0.13.12 和 elan，解压发行包并将其 `bin/` 加入 `PATH`。首次使用时在解压目录运行以下命令。

```sh
rift setup
./lean/setup.sh
rift login
rift solve examples/first.mps
```

示例的最优目标值为 **4**。两个 Agent 分别执行 `rift solve finish` 和 `rift proof finish`。控制器收到两个信号就结束，保留实际上下界、解和运行记录，不另行审核 Lean 证明。可在 `result.json` 的 `finishes` 查看信号时间。自己的模型也可直接传入 `.mps` 或 `.mps.gz` 文件。[安装指南](docs/installation.md) · [结果语义](docs/result-semantics.md)

## 实验与结果

论文原版在 MIPLIB 2017 Benchmark v2 的 240 例、单例 3,600 秒条件下，RIFT 有 **225** 例通过事后验收。对比结果使用相同的匿名化输入和本地资源限制，RIFT 额外使用远端模型推理。

运行时的 `optimal` 表示容差意义下的最优，可能依赖 Adaptive 提供的全局界。查看结果中的 `relative_gap`、`termination.trust` 和 `dual_trust`，并按实际用途核查全局结论。 [复现说明](docs/reproducibility.md) · [结果语义](docs/result-semantics.md)

## 引用

引用 RIFT 的方法或基准结果时，请引用 Bai、Hu 和 Chen 于 2026 年发布的论文。 [论文（arXiv:2612.10892）](https://arxiv.org/abs/2612.10892) · [BibTeX 引用指南](README.md#citation)

[英文首页与终端演示](README.md) · [配置](docs/configuration.md) · [参与贡献](CONTRIBUTING.md) · [Apache 2.0 许可证](LICENSE)
