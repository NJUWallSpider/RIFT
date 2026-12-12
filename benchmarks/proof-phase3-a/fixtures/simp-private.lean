-- verified
by
  intro x feasible
  have rows := feasible.2
  simp only [Rift.Target.model, List.forall_mem_singleton] at rows
  have lower := rows.1
  norm_num [Rift.InBounds, Rift.Activity] at lower
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective,
    Rift.Mip.Objective, Rift.Activity]
  linarith only [lower]
