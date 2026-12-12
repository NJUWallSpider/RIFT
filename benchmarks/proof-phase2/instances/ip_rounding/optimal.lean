-- verified
by
  intro x feasible
  have r0 := (feasible.2 (Rift.Target.model.rows[0]'(by decide)) (List.getElem_mem (by decide))).1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r0
  have c0 := feasible.1 0 (Rift.Target.model.columns[0]'(by decide)) (by rfl)
  obtain ⟨z0, hz0⟩ := c0.2 (by rfl)
  have hzReal : (1 : ℝ) < (z0 : ℝ) := by linarith
  have hzInt : (1 : ℤ) < z0 := by exact_mod_cast hzReal
  have hzAtLeast : (2 : ℤ) ≤ z0 := Int.add_one_le_iff.mpr hzInt
  have hzAtLeastReal : (2 : ℝ) ≤ (z0 : ℝ) := by exact_mod_cast hzAtLeast
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity]
  linarith
