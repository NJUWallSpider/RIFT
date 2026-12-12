-- verified
by
  intro x feasible
  have r0 := (feasible.2 (Rift.Target.model.rows[0]'(by decide)) (List.getElem_mem (by decide))).1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r0
  have r1 := (feasible.2 (Rift.Target.model.rows[1]'(by decide)) (List.getElem_mem (by decide))).1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r1
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity]
  linarith
