-- verified
by
  intro x hx
  have hrows := hx.2
  simp only [Rift.Target.model, List.forall_mem_singleton] at hrows
  have hlower := hrows.1
  norm_num [Rift.InBounds, Rift.Activity] at hlower
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective,
    Rift.Mip.Objective, Rift.Activity]
  linarith only [hlower]
