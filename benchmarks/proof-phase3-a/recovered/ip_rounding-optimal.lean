-- verified
by
  intro x hx
  obtain ⟨z, hz⟩ := (hx.1 0 _ rfl).2 rfl
  have hrow := (hx.2 _ (List.mem_cons_self ..)).1
  norm_num [Rift.Activity] at hrow
  have hzLower : 2 ≤ z := by
    by_contra! h
    have hzUpper : (z : ℝ) ≤ 1 := by
      exact_mod_cast (show z ≤ 1 by omega)
    rw [hz] at hrow
    linarith
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective,
    Rift.Mip.Objective, Rift.Activity]
  rw [hz]
  have hzLowerReal : ((2 : ℤ) : ℝ) ≤ (z : ℝ) := Int.cast_le.mpr hzLower
  simpa only [Int.cast_ofNat] using hzLowerReal
