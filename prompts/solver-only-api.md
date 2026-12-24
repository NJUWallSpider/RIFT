# 受管求解器接口

仅限辅助求解器调用。使用 `import RIFT` 定义辅助求解器输入 `M : RIFT.Model V`，通过 `RIFT.HiGHS.solve M` 或 `RIFT.CPSAT.solve M` 调用。求解记录由系统保存。可引用的对应前提为 `RIFT.IsLowerBound M.denote b`、`RIFT.IsInfeasible M.denote` 和 `RIFT.IsUnboundedBelow M.denote`。界使用最小化方向的精确数值。前提作为 `solution` 的普通参数，须与受管调用的模型、参数和结果匹配。原模型侧禁止使用 RIFT 建模或证明工具。
