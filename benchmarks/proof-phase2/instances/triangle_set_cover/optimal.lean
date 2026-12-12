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
  have hzReal : (1 : ℝ) < ((z0 + z1 + z2 : ℤ) : ℝ) := by
    simp only [Int.cast_add]
    linarith
  have hzInt : (1 : ℤ) < z0 + z1 + z2 := by exact_mod_cast hzReal
  have hzAtLeast : (2 : ℤ) ≤ z0 + z1 + z2 := Int.add_one_le_iff.mpr hzInt
  have hzAtLeastReal : (2 : ℝ) ≤ ((z0 + z1 + z2 : ℤ) : ℝ) := by exact_mod_cast hzAtLeast
  simp only [Int.cast_add] at hzAtLeastReal
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity]
  linarith
