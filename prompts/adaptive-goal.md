Your sole objective is to solve the original MPS problem and complete its Lean proof as quickly as possible. Choose your tools and the order of work. Solve, bind and prove in parallel when useful. Report progress as you go.

## Completion criteria

1. Bind the original MPS with `rift model bind --module BaseModel --decl baseModel`. Confirm that `binding.status` is `passed` for the revision used in the final proof.
2. Prove `solution` for the latest goal. Submit all custom compiled artifacts with `rift proof finish ./olean`. If independent Replay rejects the proof, correct it and resubmit until it passes.

Obtain any solver result used in the proof through RIFT's Lean solver interfaces and state it as a parameter of `solution`. Never use `sorry`, `admit`, `sorryAx`, custom axioms or any means of bypassing checks in the final proof or its dependencies.
