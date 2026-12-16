# RIFT

**在求解过程中设计算法的混合整数规划工具**

RIFT v0.2.0 同时运行原生求解器、Adaptive 和 Proof。Adaptive 针对当前 MPS 编写并执行算法，Proof 独立研究原模型的全局界或不可行性。Controller 用 MIPLIB Checker 检查候选解。只有 Baseline 自身的依据足够，或 VERIFT 正式核验通过，才会报告成功。

> [!IMPORTANT]
> 模型内容和工具输出可能进入远端模型上下文。`--network off` 限制工具访问公网并关闭网页搜索。Codex 仍需连接远端模型服务。两名 Agent 均可读取模型，Proof 还可只读访问 Adaptive 的工作区和经过过滤的活动记录。Observer 可只读查看两名 Agent 的工作区、公开研究活动和草稿回执。`baseline-only` 限制求解工具，两名 Agent 仍会运行。

Observer 默认开启。即使 Adaptive 已结束，Proof 的研究、Lean 检查、正式提交和核验结果仍可触发汇报。默认在求解开始 7 秒后启动，两次模型汇报之间至少间隔 15 秒，60 秒无更新时触发心跳。可在 `[observer]` 调整间隔，或用 `--no-observer` 关闭。草稿通过与正式结案会分开显示。

## 开始使用

发行包面向 Apple Silicon 上的 macOS 15+ 和 x86-64 上的 Ubuntu 24.04。安装 uv 0.13.12，解压发行包并将其 `bin/` 加入 `PATH`。完整核验还需要 Rustup、elan、Git 和平台沙箱。从源码构建时将匹配的 VERIFT 放在相邻目录，或用 `RIFT_VERIFT_SOURCE` 指定。

```sh
rift setup
rift doctor
rift login
rift solve examples/first.mps
```

示例的最优目标值为 **4**。求解完成后按 `q` 退出终端界面。自己的模型也可直接传入 `.mps` 或 `.mps.gz` 文件。 [安装指南](docs/installation.md) · [发行包](https://github.com/NJUWallSpider/RIFT/releases)

## 证明、复用和重放

Proof 在独立的 Codex Goal 中使用随版本校验的 VERIFT Skill。没有规定证明路线。Proof 可随时独立提交全局界或不可行性证明，无需等待 Adaptive 报告界。Controller 结合核验结果和最新可行解判定能否结案。候选 Gap 即使为零，也可能仍在等待正式核验。Adaptive 可用 `rift finish` 结束自己的工作，已受理的任务继续执行。

Proof 工作区的 `verift verify` 和 Python `session.verify` 将单模型草稿交给受控 Worker。Lean 定理和获准的求解事实可在本次会话复用。草稿不会自动结案。运行 `rift-proof submit --case out/case --proof out/proof` 后，宿主核对原件、命题和策略。`rift replay RUN/review --model ORIGINAL.mps` 在空状态复核，复核 Baseline 时仍信任其原生全局结论。

`rift solver-env` 显示 RIFT 管理的 HiGHS 和 OR-Tools 库、版本及构建身份。VERIFT 不单独安装求解器。允许使用 CP-SAT 时，Adaptive 和 Proof 只读共享同一份 OR-Tools。RIFT 在后台并行预热，完成后将耗时和状态写入运行目录的 `ortools-warmup.json`。`rift doctor` 会说明各项能力是否可用。默认允许受控 NATIVE 和 CP-SAT，数值 HiGHS MIP 默认关闭。详见[验证与部署](docs/verification.md)。

## 实验与结果

论文采用历史版本，在 MIPLIB 2017 Benchmark v2 的 240 例、单例 3,600 秒条件下，RIFT 有 **225** 例通过事后验收。对比结果使用相同的匿名化输入和本地资源限制，RIFT 额外使用远端模型推理。该历史统计沿用当时的验收方式。v0.2.0 的新判据单独验证了两个样例。查看结果中的 `termination.trust` 和 `dual_trust`，并按实际用途核查全局结论。 [复现说明](docs/reproducibility.md) · [结果语义](docs/result-semantics.md)

## 引用

引用 RIFT 的方法或基准结果时，请引用 Bai、Hu 和 Chen 于 2026 年发布的论文。 [论文（arXiv:2612.10892）](https://arxiv.org/abs/2612.10892) · [BibTeX 引用指南](README.md#citation)

[英文首页与终端演示](README.md) · [配置](docs/configuration.md) · [参与贡献](CONTRIBUTING.md) · [Apache 2.0 许可证](LICENSE)
