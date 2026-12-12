# Phase 3-B/C1 历史输入

从仓库根目录在 Linux / WSL 中执行。需本地准备包含 `proof prepare` 的 RIFT 和 GMP Checker、RIFT 论文复现归档，以及原始 MIPLIB gzip 模型或已按历史流程重建的冻结模型。物化程序核对归档及模型 SHA-256，Proof Task 使用 RIFT 生成的 BLAKE3 绑定模型和目标。以下路径按本地实际环境填写。[历史重建程序](../proof-phase2/materialize-history.py) · [RIFT 发布页](https://github.com/NJUWallSpider/RIFT/releases) · [MIPLIB 实例目录](https://miplib.zib.de/WebData/instances/)

```sh
C1=benchmarks/proof-phase3-c1/runs/repro-inputs
B=benchmarks/proof-phase3-b/runs/repro-inputs
GFD=gfd-schedulen180f7d50m30k18
RIFT_ARCHIVE=/path/to/rift-reproducibility-v1.tar.gz
MIPLIB_MODELS=/path/to/miplib-models

python3 -B benchmarks/proof-phase2/materialize-history.py \
  --archive "$RIFT_ARCHIVE" --output "$C1/history" --instance leo2 \
  --model-dir "$MIPLIB_MODELS"
python3 -B benchmarks/proof-phase2/materialize-history.py \
  --archive "$RIFT_ARCHIVE" --output "$B/history" --instance "$GFD" \
  --model-dir "$MIPLIB_MODELS"

"$A_RIFT" proof --task-seconds 160 prepare "$C1/history/leo2/model.mps.gz" \
  --bound 404655210 --output "$C1/baseline-leo2" > "$C1/baseline-leo2-prepare.json"
/usr/bin/time -f 'elapsed_s=%e max_rss_kib=%M' -o "$B/baseline-gfd-prepare.time" \
  "$A_RIFT" proof --task-seconds 160 prepare "$B/history/$GFD/model.mps.gz" \
  --bound 1 --output "$B/baseline-gfd" > "$B/baseline-gfd-prepare.json"
python3 -B benchmarks/proof-phase3-c1/prepare-historical-inputs.py all \
  --c1-inputs "$C1" --b-inputs "$B"
```

先将 `A_RIFT` 设为支持 `proof prepare` 的 RIFT 路径。复现原始阶段计时应使用相同的 Phase 3-A 构建。上述命令使用新输出目录。RIFT 保存原始 gzip 字节，冻结文件名仍为 `model.mps`。默认准备 gfd 和 leo2 E3。生成 E1/E2 时，在同一次准备命令中附加 `--leo2-values /path/to/frozen-column-values.json`。输入为按 GMP 导出的 `exact-model.json` 冻结列顺序排列的 11,100 项字符串 JSON 数组，每项为精确整数、有限小数或有理数。准备脚本精确预筛赋值、变量域、行和目标值，生成证书及独立的 E2 工作区。正式验证使用 Lean。[证书准备脚本](prepare-historical-inputs.py)

| 实验 | 任务路径（相对于 C1 输入目录） | Agent 可获得的材料 |
| --- | --- | --- |
| E1 | `leo2-task-e1.json` | 无 Agent，直接检查 `leo2-known-witness.json` |
| E2 | `leo2-task-e2.json` | 历史材料和独立工作区中的 `known-exact-witness.json` |
| E3 | `leo2-task-e3.json` | 原样恢复的历史工作区、归档 transcript 投影与 Claim 证据 |

历史归档保留工作区子集及 transcript 投影。E2 工作区复制该子集后附加用户给定的见证，位于 E3 工作区外。任务均保留历史 session ID、Claim 310 及原模型和目标的 BLAKE3。公开分支随附实验结果和认证回执，原始见证向量、外部模型及重建数据由本地提供。[公开实验记录范围](../PROOF-EXPERIMENT-ARCHIVE.md)

gfd 基线任务为 B 输入目录的 `gfd-task-baseline.json`，保留历史 Claim 13 和完整 Lean 目标。输入来源、哈希、尺寸与目标支撑见 `leo2-input-provenance.json` 和 `gfd-input-provenance.json`。

## C1 实验执行

`C1_RIFT` 指向已经构建且支持 `rift proof witness` 的当前二进制。默认输入为本目录的 `runs/inputs`，可用 `--inputs` 指定另一份准备好的目录。每次运行使用新的持久输出路径。以下命令从仓库根目录执行。

```sh
python3 -B benchmarks/proof-phase3-c1/run-experiments.py \
  --rift "$C1_RIFT" --inputs "$C1" --output benchmarks/proof-phase3-c1/runs/c1-offline \
  --stage e1 --task-seconds 720 --outer-seconds 780

# 分别运行真实 Agent 复测。这里使用的是历史回放预算。
python3 -B benchmarks/proof-phase3-c1/run-experiments.py \
  --rift "$C1_RIFT" --inputs "$C1" --output benchmarks/proof-phase3-c1/runs/leo2-e2 \
  --stage e2 --task-seconds 900 --outer-seconds 960
python3 -B benchmarks/proof-phase3-c1/run-experiments.py \
  --rift "$C1_RIFT" --inputs "$C1" --output benchmarks/proof-phase3-c1/runs/leo2-e3 \
  --stage e3 --task-seconds 420 --outer-seconds 480
python3 -B benchmarks/proof-phase3-c1/run-experiments.py \
  --rift "$C1_RIFT" --output benchmarks/proof-phase3-c1/runs/c1-small-repro \
  --stage small --task-seconds 100 --outer-seconds 130
python3 -B benchmarks/proof-phase3-c1/run-experiments.py \
  --rift "$C1_RIFT" --output benchmarks/proof-phase3-c1/runs/c1-packed-repro \
  --stage packed --task-seconds 150 --outer-seconds 185
```

每个阶段保存实际命令、原始 stdout/stderr、可取得的 GNU time 峰值 RSS、退出码及 RIFT JSON。总汇 `results.jsonl` 和 `summary.json` 分开统计 E1、E2、E3 与小模型准备和验收。脚本以 JSON 中的正式 `disproved` 判定和任务绑定识别认证成功，缺失模型返回的通用退出码 1 单独记录。[实验运行脚本](run-experiments.py)
