-- verified
by
  intro x feasible
  obtain ⟨z, hz⟩ :=
    (feasible.1 0 { lower := some 0, upper := some 4, integer := true } rfl).2 rfl
  have row := feasible.2 { lower := some 3, upper := none, entries := [(0, 2)] }
    (by simp [Rift.Target.model])
  norm_num [Rift.InBounds, Rift.Activity, hz] at row
  have realGreater : (1 : ℝ) < (z : ℝ) := by linarith
  have intGreater : (1 : ℤ) < z := by exact_mod_cast realGreater
  have intBound : (2 : ℤ) ≤ z := by omega
  have realBound : (2 : ℝ) ≤ (z : ℝ) := by exact_mod_cast intBound
  simpa [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective,
    Rift.Mip.Objective, Rift.Activity, hz] using realBound
