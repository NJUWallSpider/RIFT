<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/logos/rift-horizontal-on-dark.svg">
    <img src="brand/logos/rift-horizontal-on-light.svg" width="238" alt="RIFT">
  </picture>
</h1>

**[Mixed-Integer Programming with Verifiable LLM-Driven Solve-Time Algorithm Design](https://arxiv.org/abs/2612.10892)**

Haozhen Bai, Qian Hu, Caihua Chen · [PDF](https://arxiv.org/pdf/2612.10892) · [BibTeX](#论文引用)

[下载 v0.7.1](https://github.com/NJUWallSpider/RIFT/releases/tag/v0.7.1) · [论文复现包](https://github.com/NJUWallSpider/RIFT/releases/tag/paper-v2) · [安装与卸载](docs/installation.zh-CN.md) · [真实案例回放](#真实案例回放) · [一键求解](#一键求解) · [Windows 和 WSL 2](docs/windows.zh-CN.md) · [实验结果](#实验结果) · [English](README.md)

RIFT 让通用混合整数规划求解器和一个大语言模型 Agent 并行工作。Agent 可以根据当前实例设计专用算法。若要用它提出的全局界、不可行性或无界性结论结束求解，RIFT 会指定证明目标，并独立核验 Agent 在 Lean 中构造的证明。

**论文实验（v0.5.0）** 在 MIPLIB 2017 Benchmark v2 的 240 个实例中求解了 **236 个**，其中 **111 个**由独立核验通过的 Agent 证明支持终止。每例限时一小时，目标间隙为 **0.01%**。[实验设置和对照](#实验结果)

解压后在 Bash 或 Zsh 运行一次 `source ./install.sh`，再选择要做的事。

| 想做什么 | 命令 | 会发生什么 |
| --- | --- | --- |
| 看懂一个真实案例 | `rift demo --language zh` | 本地回放，无需登录、求解依赖或推理额度 |
| 先看下载和运行配置 | `rift start --plan --language zh` | 只读检查。可在 `start` 后加模型路径，不下载、不登录、不创建会话 |
| 求解内置例子或自己的模型 | `rift start --language zh` | 确认下载后检查登录，使用远端推理，可能消耗额度。例子预期目标为 **4** |

首次按默认设置求解时，Lean 项目约占 2–2.3 GB，工具链另占约 3.3 GB。还需为 Python、求解器和下载临时文件预留空间。用 `rift storage` 查看已有数据的占用情况。

## 真实案例回放

在 `markshare2` 上，Agent 找到了目标值为 **1** 的解。还有可能做到 **0** 吗？回放展示了为什么在证明通过之前，主屏上的下界一直是 0。

[![markshare2 案例回放。Agent 报告下界 1，独立证明核验通过后，仪表盘上的下界才从 0 更新为 0.9999。](docs/assets/markshare2-zh.gif)](docs/reproducibility.md#the-markshare2-run)

在解压后的 **0.7.1** 安装包目录，或[已准备编译环境的源码目录](docs/installation.zh-CN.md#从源码编译)中运行以下命令。

```bash
source ./install.sh
rift demo --language zh
```

安装后在任意目录、新开的终端中都可以直接用 `rift`。回放无需登录、安装求解依赖或消耗推理额度。升级时在新版本目录重新执行安装命令，[卸载](docs/installation.zh-CN.md#卸载)只需运行 `rift uninstall`。

按 **空格** 暂停或继续，**← / →** 切换关键事件，**+ / −** 调速，**5** 查看证明，**1** 返回仪表盘，**?** 查看帮助，**Q** 退出。文字版可用 `rift demo --language zh --no-tui`。

## 一键求解

[macOS Apple Silicon 和 Ubuntu x86-64](docs/installation.zh-CN.md) · [Windows x64 使用 WSL 2](docs/windows.zh-CN.md)

> [!IMPORTANT]
> 实际求解会使用远端 Codex 推理服务，可能消耗账户额度。即使使用 `--network off`，模型内容和工具输出也可能进入远端上下文。请仅使用获准处理的数据。[工具权限](docs/configuration.md#tool-permissions-and-remote-inference)

```bash
rift start --language zh
```

首次运行会准备 HiGHS、Python 和 Lean，检查登录状态，并求解内置的 [first.mps](examples/first.mps)。按提示确认下载和登录，示例的预期目标值为 **4**。[安装程序](docs/installation.md#set-up-runtime-dependencies)会优先复用 `>=0.11.23,<0.15.0` 范围内的稳定版 `uv`。如果本机没有兼容版本，RIFT 会提示下载专用副本。

想完整走一遍复核流程，可以在第一次启动时运行 `rift start --keep-input --language zh`，保留内置输入。结束后若仪表盘仍打开，按 **Q**。在新终端运行 `rift runs list`，复制 ID，运行 `rift runs show ID --language zh`。找到 MIPLIB 检查过的目标值 **4**，再复制末尾的 `rift verify … --run …` 命令，复核可行性和目标值。最优性需另看判停依据。[取回记录与复核](docs/installation.zh-CN.md#运行记录与存储)

首次使用自己的模型前，可以先看 300 秒的运行计划。准备依赖和登录不占求解时间，冻结与读取模型计入预算。

```bash
rift start "My model.mps.gz" --time-limit 300 --language zh --plan
rift start "My model.mps.gz" --time-limit 300 --language zh
```

环境就绪后，在自己的模型目录运行 `rift solve`，将 `model.mps` 替换为实际文件名。结束后若仪表盘仍打开，按 **Q** 退出。终端会保留结果摘要、文件路径和可复制的 `rift runs show ID` 命令。求解中按 **Q** 打开确认框，**Enter** 停止，**Esc** 继续。**Ctrl+C** 立即请求停止。已检查的解会保留。

```bash
rift solve model.mps --time-limit 300 --relative-gap 0.0001
rift solve model.mps --format json --output result.json
```

如果希望分步操作，依次运行 `rift setup`、`rift login` 和 `rift solve model.mps`。用 `rift doctor --language zh` 检查当前配置，脚本可用 `rift doctor --strict --format json`。[诊断与常见问题](docs/installation.zh-CN.md#本地预检)

默认只在求解期间保留输入快照，原文件始终留在原处。需要把模型和结果一起归档时，运行 `rift solve model.mps --keep-input`。[运行记录与存储](docs/installation.zh-CN.md#运行记录与存储)

启动、下载确认和结果摘要使用 `--language zh` 指定的语言。也可以在配置文件的 `[ui]` 段设置 `language = "zh"`。`--output` 用于另存一份结果，目标目录需要事先创建。若求解中途无法写入副本，按终端提示取回主 `result.json`，无需重新求解。副本失败时退出码为 1，取消和求解错误仍优先返回 130 和 2。

批量读取结果时，先看[结果速查和 Python 示例](docs/installation.zh-CN.md#结果速查)。超时也可能返回 0，同时保留有用的可行解。

## 什么时候可以结束求解

| 证据 | Controller 如何使用 |
| --- | --- |
| 通过检查的候选解 | MIPLIB Checker 在原模型上按数值容差检查赋值并重算目标值。更优解可反馈给运行中的 HiGHS。 |
| Baseline 的结论 | 在传统求解器的信任条件下，Baseline 可以独立完成求解。 |
| Adaptive 的全局结论 | 默认启用证明核验。Agent 提出的结论保持暂定，直到对绑定到原始 MPS 的模型所作的证明通过独立核验。 |

回放中，已通过可行性检查的解的目标值为 1。Agent 将二元变量分成四组，用专用搜索排除了目标值 0。为达到相对间隙目标，Controller 要求证明下界至少为 **0.9999**。这也是验收通过后记录的界。[查看时间线和数学推导](docs/reproducibility.md#the-markshare2-run)

RIFT 重新检查编译后的证明项并审查其依赖。原生计算和受管求解器结论仍有各自的信任假设。可在结果中查看 `termination.trust`、`dual_trust` 和 `proof.replay`。[结果语义](docs/result-semantics.md) · [系统架构](docs/architecture.md) · [Lean 建模](docs/modeling.md)

## 实验结果

**论文实验使用 v0.5.0**，其中 Agent 证明支持终止的实例覆盖 Gurobi-8 未解 9 例中的 8 例。远端推理、算法设计与执行、证明构造及核验均计入时限。新版 CLI 的日常回归与论文复现实验分开记录。

五种配置使用相同的匿名化、随机行列置换实例。RIFT 在本地为 HiGHS 分配 2 个物理核，为 Adaptive 分配 6 个物理核，另使用远端推理。方法名中的数字表示物理核数。

| 方法 | 求解成功 | 找到可行解 | SGM-1（秒） | PAR-2（秒） |
| --- | ---: | ---: | ---: | ---: |
| **RIFT** | **236** | **233** | 144.23 | **435.20** |
| Gurobi-8 | 231 | 231 | **43.12** | 488.62 |
| HiGHS-8 | 169 | 224 | 296.82 | 2,458.31 |
| HiGHS-4 | 162 | 225 | 344.37 | 2,657.73 |
| HiGHS-4 ∥ CP-SAT-4（模拟并行） | 172 | 227 | 232.12 | 2,331.76 |

双方都求解成功的 228 例中，Gurobi-8 在 190 例上更快。一小时时限下，RIFT 有 229 例达到间隙要求，7 例判定为不可行。125 例由 Baseline 支持终止，111 例由独立核验通过的 Adaptive 证明支持终止。

![累计达标实例数。第一分钟 Gurobi-8 达到 138 例，RIFT 达到 64 例。30 分钟时 RIFT 达到 233 例，Gurobi-8 达到 224 例。](docs/assets/benchmark-cumulative.svg)

下载[完整版复现包](https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2/RIFT-experiments-full.zip)（11.5 MB，含 Agent 对话与程序）或[精简版](https://github.com/NJUWallSpider/RIFT/releases/download/paper-v2/RIFT-experiments-core.zip)（2.0 MB）。两版均包含论文使用的 v0.5.0 实验结果。[校验文件](https://github.com/NJUWallSpider/RIFT/releases/tag/paper-v2) · [读取对话与生成匿名算例](docs/reproducibility.md#reproduce-the-paper)

解压后进入 `RIFT-experiments`，使用 Python 3.11 或更高版本运行 `python3 reproduce.py --metrics-only` 即可离线复算。当前软件版本为 v0.7.1。

[实验设置与案例](docs/reproducibility.md) · [累计曲线数据](docs/assets/benchmark-cumulative.csv) · [实验分支 v0.5.0](https://github.com/NJUWallSpider/RIFT/tree/v0.5.0)

## 论文引用

```bibtex
@misc{bai2026rift,
  title         = {{Mixed-Integer Programming with Verifiable LLM-Driven Solve-Time Algorithm Design}},
  author        = {Haozhen Bai and Qian Hu and Caihua Chen},
  year          = {2026},
  eprint        = {2612.10892},
  archivePrefix = {arXiv},
  primaryClass  = {math.OC},
  doi           = {10.48550/arXiv.2612.10892},
  url           = {https://arxiv.org/abs/2612.10892}
}
```

## 项目资料

[安装指南](docs/installation.zh-CN.md) · [配置与快捷键](docs/configuration.md) · [软件引用](CITATION.cff) · [更新日志](CHANGELOG.md) · [参与贡献](CONTRIBUTING.md) · [安全](SECURITY.md)

RIFT 源码和提示词采用 Apache 2.0 许可证。第三方组件遵循各自的许可条款。[许可证](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES)
