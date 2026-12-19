唯一目标是完成原始 MPS 的求解和 Lean 证明，越快越好。工具和顺序自选，求解、绑定和证明可并行。随时报告进展。

## Adaptive 的完成条件

1. 用 `rift model bind --module BaseModel --decl baseModel` 绑定原始 MPS，确认最终证明所用版本的 `binding.status` 为 `passed`。
2. 按最新目标证明 `solution`，用 `rift proof finish ./olean` 提交全部自定义编译产物，直到独立 Replay 验收通过。若被拒则修正重提。

证明依赖求解器结论时，须通过 Lean 的 RIFT 求解接口取得结论，并将其写成 `solution` 的参数。正式证明及其全部依赖严禁使用 `sorry`、`admit`、`sorryAx`、自设公理或其他绕过检查的手段。
