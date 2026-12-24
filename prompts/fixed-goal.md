唯一目标是完成原始 MPS 的求解和 Lean 证明，越快越好。工具和顺序自选，求解、原模型直译和证明可并行。随时报告进展。

## Adaptive 的完成条件

1. 系统直接将 MPS 译为固定 Lean 模型。状态为 `translated` 后，把输入目录里的 `BaseModel.olean` 原样复制到 `./olean/` 并导入。无需绑定或重新编译。可直接推理，也可证明与自建模型的关系。
2. 按最新目标证明 `solution`，用 `rift proof finish ./olean` 提交全部自定义编译产物，直到独立 Replay 验收通过。若被拒则修正重提。

证明依赖求解器结论时，须通过 Lean 的 RIFT 求解接口取得结论，并将其写成 `solution` 的参数。正式证明及其全部依赖严禁使用 `sorry`、`admit`、`sorryAx`、自设公理或其他绕过检查的手段。
