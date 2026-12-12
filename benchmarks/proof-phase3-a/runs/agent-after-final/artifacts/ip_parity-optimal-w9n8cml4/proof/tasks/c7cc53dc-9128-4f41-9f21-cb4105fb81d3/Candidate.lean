-- verified
by
  intro x feasible
  rcases feasible with ⟨columns, rows⟩
  have xColumn := columns 0 { lower := some 3, upper := some 8, integer := true } rfl
  have yColumn := columns 1 { lower := some 0, upper := some 4, integer := true } rfl
  have xLower : (3 : ℝ) ≤ x 0 := by
    simpa using xColumn.1.1
  obtain ⟨z, yInteger⟩ := yColumn.2 rfl
  have parity := rows { lower := some 0, upper := some 0, entries := [(0, 1), (1, -2)] }
    (by simp [Rift.Target.model])
  norm_num [Rift.InBounds, Rift.Activity] at parity
  have link : x 0 = 2 * (z : ℝ) := by
    linarith [parity.1, parity.2, yInteger]
  have twiceLower : (3 : ℝ) ≤ 2 * (z : ℝ) := by
    simpa only [link] using xLower
  have twiceLowerInt : (3 : ℤ) ≤ 2 * z := by
    exact_mod_cast twiceLower
  have yLowerInt : (2 : ℤ) ≤ z := by
    omega
  have yLower : (2 : ℝ) ≤ (z : ℝ) := by
    exact_mod_cast yLowerInt
  norm_num [Rift.Target.bound, Rift.Mip.CanonicalObjective, Rift.Mip.Objective,
    Rift.Target.model, Rift.Activity]
  linarith
