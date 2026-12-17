# RIFT

**在求解过程中设计算法的混合整数规划工具**

RIFT 在终端并行运行原生求解器和 Codex。Codex 可以针对当前 MPS 模型编写并执行专用方法，控制器汇总上下界，并通过 MIPLIB Checker 核验候选解。

> [!IMPORTANT]
> 模型内容和工具输出可能进入远端模型上下文。`--network off` 限制工具访问公网并关闭网页搜索。Codex 仍需连接远端模型服务。`baseline-only` 只限制 Adaptive 可用的求解器。

默认 `rift setup` 使用 Git、Python 3.10+ 和 elan 安装 Lean 4.36.0 与完整 Mathlib。只安装传统求解依赖可使用 `rift setup --no-lean`。

本分支新增 [Lean 证明与独立核验](proof/README.md)。Adaptive 同时负责求解和证明。候选界与已检查的可行解满足 Gap 要求后，Controller 自动派发唯一的数值证明目标。用 `rift proof verify myproof` 提交。原生求解器仍可独立结案。下文的历史跑分来自改动前的版本。

## 开始使用

发行包面向 Apple Silicon 上的 macOS 15+ 和 x86-64 上的 Ubuntu 24.04。安装 uv 0.13.12，解压发行包并将其 `bin/` 加入 `PATH`。在解压后的目录中执行以下三条命令。

```sh
rift setup
rift login
rift solve examples/first.mps
```

示例的最优目标值为 **4**。求解完成后按 `q` 退出终端界面。自己的模型也可直接传入 `.mps` 或 `.mps.gz` 文件。 [安装指南](docs/installation.md) · [发行包](https://github.com/NJUWallSpider/RIFT/releases)

## 实验与结果

在 MIPLIB 2017 Benchmark v2 的 240 例、单例 3,600 秒条件下，RIFT 有 **225** 例通过事后验收。对比结果使用相同的匿名化输入和本地资源限制，RIFT 额外使用远端模型推理。运行时的 `optimal` 或 `gap_limit` 可能依赖 Adaptive 提供的全局界。查看结果中的 `termination.trust` 和 `dual_trust`，并按实际用途核查全局结论。 [复现说明](docs/reproducibility.md) · [结果语义](docs/result-semantics.md)

## 引用

引用 RIFT 的方法或基准结果时，请引用 Bai、Hu 和 Chen 于 2026 年发布的论文。 [论文（arXiv:2612.10892）](https://arxiv.org/abs/2612.10892) · [BibTeX 引用指南](README.md#citation)

[英文首页与终端演示](README.md) · [配置](docs/configuration.md) · [参与贡献](CONTRIBUTING.md) · [Apache 2.0 许可证](LICENSE)
