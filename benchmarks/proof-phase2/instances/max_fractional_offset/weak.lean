-- verified
by
  intro x feasible
  have r0 := (feasible.2 (Rift.Target.model.rows[0]'(by decide)) (List.getElem_mem (by decide))).2
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r0
  have c1 := feasible.1 1 (Rift.Target.model.columns[1]'(by decide)) (by rfl)
  have lower1 := c1.1.1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at lower1
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity]
  linarith
