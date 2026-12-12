-- verified
by
  intro x feasible
  have r0 := (feasible.2 (Rift.Target.model.rows[0]'(by decide)) (List.getElem_mem (by decide))).1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r0
  have r1 := (feasible.2 (Rift.Target.model.rows[1]'(by decide)) (List.getElem_mem (by decide))).1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r1
  have r2 := (feasible.2 (Rift.Target.model.rows[2]'(by decide)) (List.getElem_mem (by decide))).1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r2
  have c0 := feasible.1 0 (Rift.Target.model.columns[0]'(by decide)) (by rfl)
  obtain ⟨z0, hz0⟩ := c0.2 (by rfl)
  have c1 := feasible.1 1 (Rift.Target.model.columns[1]'(by decide)) (by rfl)
  obtain ⟨z1, hz1⟩ := c1.2 (by rfl)
  have c2 := feasible.1 2 (Rift.Target.model.columns[2]'(by decide)) (by rfl)
  obtain ⟨z2, hz2⟩ := c2.2 (by rfl)
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity]
  linarith
