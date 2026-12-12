# gfd Claim 13 原始完整目标基线

实例为 `gfd-schedulen180f7d50m30k18`。任务保留历史 Claim 13 和源 session，原 Adaptive 证据中的下界是 1。精确导出显示模型有 227,535 列、457,985 行和 1,233,372 个非零矩阵元素。最小化目标偏移为 0，只有第 188,053 个列索引一项，系数为 1。该列 `X00203803` 为整数，域为 [1, 126080]。[输入复现](../proof-phase3-c1/INPUTS.md) · [输入身份](runs/inputs/gfd-input-provenance.json)

| 指标 | 实测 |
| --- | --- |
| 冻结 MPS gzip 字节数 | 13,797,030 |
| GMP 精确模型 JSON 字节数 | 100,070,007 |
| 完整 Lean 目标字节数 | 64,154,052 |
| Phase 3-A 目标准备 | 30.00 秒，峰值 RSS 457,740 KiB |
| Lean 完整目标冷编译 | 退出码 124，计时 86.59 秒，峰值 RSS 687,756 KiB |
| 编译产物与证明状态 | 未生成 `.olean`，候选生成与独立认证尚未进入 |

准备和编译分别计时，阶段墙钟合计 116.59 秒。编译使用既有依赖缓存和全新的目标产物路径。记录的 86.59 秒为 `/usr/bin/time` 实测，命令设置 89 秒终止边界并保留 1 秒强制清理窗口。Lean 为 4.24.0，提交 `797c613eb9b6d4ec95db23e3e00af9ac6657f24b`，Mathlib 固定为 `f897ebcf72cd16f89ab4577d0c826cd14afaafc7`。[准备计时](runs/inputs/baseline-gfd-prepare.time) · [编译计时](runs/inputs/baseline-gfd-compile/metrics.txt) · [编译设置](runs/inputs/baseline-gfd-compile/settings.json)

从 RIFT 根目录执行，预先设置 `LEAN_PROJECT` 为已构建的 Phase 3-A Lean 项目，`TASK_DIR` 为准备任务的绝对目录，`OUT` 为新的绝对输出目录。

```sh
mkdir -p "$OUT"
cd "$LEAN_PROJECT"
lake env lean --version > "$OUT/lean-version.txt"
/usr/bin/time -f 'elapsed_s=%e max_rss_kib=%M exit_status=%x' -o "$OUT/metrics.txt" \
  timeout --kill-after=1s 89s lake env lean -j1 -M2048 --root="$TASK_DIR" \
  -o "$OUT/RIFTTarget.olean" "$TASK_DIR/RIFTTarget.lean" \
  > "$OUT/stdout.log" 2> "$OUT/stderr.log"
```
