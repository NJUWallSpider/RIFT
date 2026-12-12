# Phase 3 Workstream A 复测

[原候选清单](original-candidates.jsonl)保留六条受影响的 Phase 2 结果。三份候选从 Phase 2 诊断日志的工具输出提取，按 RIFT 记录的 BLAKE3 核对字节。模型和目标在离线复验前重建，并与 Phase 2 各自的 BLAKE3 核对。其余三份标记为 `archived_candidate_missing`。[恢复的候选](recovered)

## 准备

需要 Python 3.11 或更新版本、分别构建的改动前后 RIFT、开启 GMP 的 RIFT checker、固定 Lean 及 Mathlib 项目和 Bubblewrap。真实复测另需可用的 Codex 登录。每次使用新的持久输出目录。示例中的 `runs/` 位于仓库，默认由 Git 忽略，可另外备份。[Phase 2 环境](../proof-phase2/README.md)

下面命令从仓库根目录执行，预先设置 `RIFT_BEFORE`、`RIFT_AFTER`、`LEAN_BEFORE` 和 `LEAN_AFTER`。两个 Lean 项目分别含与对应二进制匹配的 Wire 源码，可复用相同版本的工具链和已编译依赖。

```sh
a=benchmarks/proof-phase3-a
python3 -B "$a/reproduce.py" --output "$a/runs/recovered-before" \
  --rift "$RIFT_BEFORE" --project "$LEAN_BEFORE" recovered --variant before
python3 -B "$a/reproduce.py" --output "$a/runs/recovered-after" \
  --rift "$RIFT_AFTER" --project "$LEAN_AFTER" recovered --variant after
python3 -B "$a/reproduce.py" --output "$a/runs/fixtures-before" \
  --rift "$RIFT_BEFORE" --project "$LEAN_BEFORE" offline --variant before
python3 -B "$a/reproduce.py" --output "$a/runs/fixtures-after" \
  --rift "$RIFT_AFTER" --project "$LEAN_AFTER" offline --variant after
python3 -B "$a/reproduce.py" --output "$a/runs/phase2-regression" \
  --rift "$RIFT_AFTER" --project "$LEAN_AFTER" offline --variant after \
  --manifest benchmarks/proof-phase2/cases.json --jobs 2
```

确定性测试的 `offline` 使用新构造的机制样本，`recovered` 使用三份哈希精确匹配的候选。两类记录分别保存。脚本为每个算例保存输入副本、准备或验证的 stdout/stderr、受保护目标及判定。

## 真实 Agent

```sh
python3 -B "$a/reproduce.py" --output "$a/runs/agent-after" \
  --rift "$RIFT_AFTER" --project "$LEAN_AFTER" agent --jobs 2
```

脚本复用六个 Phase 2 算例的模型、界与证据。启动前核对模型、目标及 Prompt 哈希，继续使用 160 秒任务预算和 200 秒外层预算。Phase 2 原 standalone 会话的实际模型未能从可用日志确认。默认使用 RIFT 的默认请求方式，由服务选择模型，推理力度为 `high`。可用 `--model` 和 `--effort` 明确固定。每项新实验单独保存生效的实验参数、Proof 转录和服务器返回的模型信息。

每个输出目录包含 `run.json`、`results.jsonl`、输入副本和独立任务档案。实验结果中的 `unknown` 属于观察结果。真实 Agent 复测每项重新生成候选，即使固定模型、目标、证据和 Prompt，也会受模型路由及采样影响。

新版复测结束后，可由旧 verifier 检查本轮新候选的同一字节。该命令不启动 Agent，校验候选、目标及模型三个 BLAKE3，并记录未提交候选的任务。

```sh
python3 -B "$a/reproduce.py" --output "$a/runs/paired-before" \
  --rift "$RIFT_BEFORE" --project "$LEAN_BEFORE" paired \
  --agent-run "$a/runs/agent-after" --jobs 2
```

[Workstream A 实验报告](REPORT.md)
