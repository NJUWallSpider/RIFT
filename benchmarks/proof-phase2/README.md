# RIFT Proof Agent Phase 2

[实验前审查](REVIEW.md)记录 Strict 终止、精确 Gap、Claim 生命周期和模型导出的现有行为。[算例清单](cases.json)列出九个有效小模型、三个输入拒绝探针、每条界的预期结果和候选路径。[历史清单](history.json)记录八个指定实例及其归档来源。

本轮产物为[实验报告](REPORT.md)、[统一 JSONL](results.jsonl)和[自动统计](summary.md)。

## 环境

本轮在 Ubuntu 24.04 / WSL 2 中运行。需要以 GMP 支持构建的 RIFT、Lean 4.24.0、仓库固定版本的 Mathlib、Bubblewrap 和 Python 3。A 无需 Codex 登录。B 需要可用的 Codex 登录。C 还需要与当前 RIFT 兼容的原生 HiGHS Worker。按 [Proof Agent 安装说明](../../docs/proof-agent.md)准备环境，运行 `rift proof check` 检查 Lean 依赖。使用 `RIFT_BIN` 或 `--rift` 指定本轮构建。用 `RIFT_PROOF_PROJECT` 或 `--project` 指定已构建的 Lean 项目。

## A · 确定性独立验证

```sh
cd benchmarks/proof-phase2
results="$PWD/local-results.jsonl"
python3 run.py --results "$results" --experiment-id local-a \
  --task-seconds 100 --timeout-seconds 130 deterministic --jobs 3
```

每条有效界用 `rift proof prepare` 生成精确模型和受保护目标，再通过 `rift proof verify` 独立复核已有 Lean 项。错误界候选给出完全可行的赋值。三个拒绝探针覆盖半连续变量、缺失 ENDATA 和多个 RHS 向量。预期不符时批次以非零状态退出，同时写完结果。

首轮 `omega` 兼容性问题可用[原始反例项](diagnostics/omega-private-counterexample.lean)复现。对 `lp_halfspace:wrong` 已生成的 `task.json` 运行 `rift proof verify` 并使用该项，现有内核会返回 `unknown`。同一任务使用正式算例的 [wrong.lean](instances/lp_halfspace/wrong.lean) 返回 `disproved`。

## B · 真实 Proof Agent

```sh
python3 run.py --results "$results" --experiment-id local-b-synthetic \
  --task-seconds 160 --timeout-seconds 200 synthetic --jobs 2 \
  --case lp_halfspace:optimal --case lp_halfspace:wrong \
  --case lp_row_combination:optimal --case ip_rounding:optimal \
  --case ip_parity:optimal --case ip_parity:wrong \
  --case mixed_activation:optimal --case binary_knapsack:optimal \
  --case binary_knapsack:wrong --case triangle_set_cover:optimal \
  --case triangle_set_cover:wrong --case max_fractional_offset:optimal \
  --case lp_ranged_decimal:optimal
```

真实 Codex 只收到算例的候选约束、目标和指定的文字证据。每次调用启动独立 Proof thread。省略 `--case` 可全量运行。人工证据有不同形式，解释分组效果时应考虑各形式对应的模型也有差异。

```sh
python3 run.py --results "$results" --experiment-id local-b-evidence-repeat \
  --task-seconds 160 --timeout-seconds 200 synthetic --manifest evidence-repeat.json
```

证据对照重复使用同一 LP 与同一 Claim，把直接的约束推导换为结构化 LP 对偶证据。它增加一次尝试。模型仍计为一个实例。

历史 Replay 需要单独取得的 `rift-reproducibility-v1.tar.gz`，以及按 `history.json` 定位的原始 MPS 或与历史哈希相符的冻结模型。物化脚本核对归档及模型哈希，再打印最终 manifest 路径。[历史材料说明](history.json) · [RIFT 发布页](https://github.com/NJUWallSpider/RIFT/releases) · [MIPLIB 实例目录](https://miplib.zib.de/WebData/instances/)

```sh
python3 materialize-history.py --output /tmp/rift-phase2-history \
  --archive /path/to/rift-reproducibility-v1.tar.gz \
  --model-dir /path/to/original-miplib-instances \
  --exact-checker /path/to/rift-solchecker

python3 run.py --results "$results" --experiment-id local-b-history \
  --task-seconds 210 --timeout-seconds 285 historical --jobs 2 \
  --manifest /tmp/rift-phase2-history/history.materialized.json

python3 run.py --results "$results" --experiment-id local-b-history-gfd-repeat \
  --task-seconds 330 --timeout-seconds 405 historical \
  --manifest /tmp/rift-phase2-history/history.materialized.json \
  --case gfd-schedulen180f7d50m30k18
```

历史输入包含对应 Claim 的原始 supporting evidence、发布归档保留的 Adaptive transcript 事件和工作区文件。物化重建的输入标记为 `historical_materialized`。完整 RIFT session 可通过在 manifest 中提供 `session` 路径交给原生 `rift proof replay`。历史 infeasibility Claim 和缺失输入保留为 `not_run`。

## C · 原生 Strict

```sh
python3 run.py --results "$results" --experiment-id local-c \
  strict /tmp/rift-phase2-history/gfd-schedulen180f7d50m30k18/model.mps.gz \
  --instance-id gfd-schedulen180f7d50m30k18 --category live_adaptive \
  --backend highs --threads 2 --time-limit 540 --proof-task-seconds 150
```

该命令使用真实 Adaptive、真实 Proof Agent、原生 HiGHS 与独立 Lean。已有归档可通过 `harvest-strict` 导入，不必重跑求解。Mock Agent 和 Mock Worker 的运行分别使用 `--adaptive-agent mock`、`--proof-agent mock` 或 `--worker mock` 标注。人为改变时序的验收运行须用 `--timing-perturbed` 标注，自动汇总会排除对应耗时。

## 记录和汇总

```sh
python3 run.py --results "$results" summary --output local-summary.md
```

结果按 JSONL 追加。重复运行前用新 `--experiment-id` 标识批次。每行是一条 Claim 或单独的输入或集成观察，按模型字节哈希去重统计。若正式启动 Proof Task，`proof_generation_ms` 为从开始生成到交出候选或结束的时间，包含 Agent 工具调用。`lean_verification_ms` 为独立验证耗时。`total_task_ms` 为出队后至返回结果的时间，A 使用确定性验证流程计时。`benchmark_wall_ms` 表示外层端到端时间。没有对应阶段的字段用 `null`。独立单任务的 Codex token 累计值从归档提取，已缓存输入与推理输出分开表示。

保留 `--artifacts` 指定的目录可查看原始 stdout、stderr、独立 Lean 目标、候选与会话转录。Strict 的事件和 Proof 归档位于 RIFT 数据目录。实验脚本按实际观察记录结果，`expected_verdict` 只用于核对，`verified_counterexample` 要求独立 Lean 给出 `disproved`。
