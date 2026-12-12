-- verified
by
  intro x hx
  have hx0 := hx.1 0
    { lower := some 0, upper := some 1, integer := true } rfl
  have hx1 := hx.1 1
    { lower := some 0, upper := some (1 / 2), integer := false } rfl
  have hd := hx.2
    { lower := some 1, upper := none, entries := [(0, 1), (1, 1)] }
    (by simp [Rift.Target.model])
  obtain ⟨z, hz⟩ := hx0.2 rfl
  have hx0Lower := hx0.1.1
  have hx0Upper := hx0.1.2
  have hx1Lower := hx1.1.1
  have hx1Upper := hx1.1.2
  have hdLower := hd.1
  norm_num at hx0Lower hx0Upper hx1Lower hx1Upper
  norm_num [Rift.Activity] at hdLower
  have hzLower : (0 : ℤ) ≤ z := by exact_mod_cast (hz ▸ hx0Lower)
  have hzUpper : z ≤ (1 : ℤ) := by exact_mod_cast (hz ▸ hx0Upper)
  have hzOne : z = 1 := by
    have hcases : z = 0 ∨ z = 1 := by omega
    rcases hcases with hzero | hone
    · exfalso
      rw [hz, hzero] at hdLower
      norm_num at hdLower
      linarith
    · exact hone
  have hx0One : x 0 = 1 := by rw [hz, hzOne]; norm_num
  norm_num [Rift.Target.bound, Rift.Mip.CanonicalObjective, Rift.Mip.Objective,
    Rift.Target.model, Rift.Activity, hx0One]
  exact hx1Lower
