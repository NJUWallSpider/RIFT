-- verified
by
  intro x feasible
  have r0 := (feasible.2 (Rift.Target.model.rows[0]'(by decide)) (List.getElem_mem (by decide))).2
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at r0
  have c0 := feasible.1 0 (Rift.Target.model.columns[0]'(by decide)) (by rfl)
  have lower0 := c0.1.1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at lower0
  have upper0 := c0.1.2
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at upper0
  obtain ⟨z0, hz0⟩ := c0.2 (by rfl)
  have c1 := feasible.1 1 (Rift.Target.model.columns[1]'(by decide)) (by rfl)
  have lower1 := c1.1.1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at lower1
  have upper1 := c1.1.2
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at upper1
  obtain ⟨z1, hz1⟩ := c1.2 (by rfl)
  have c2 := feasible.1 2 (Rift.Target.model.columns[2]'(by decide)) (by rfl)
  have lower2 := c2.1.1
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at lower2
  have upper2 := c2.1.2
  norm_num [Rift.Target.model, Rift.InBounds, Rift.Activity] at upper2
  obtain ⟨z2, hz2⟩ := c2.2 (by rfl)
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity]
  have binary_value (a : ℝ) (z : ℤ) (eq : a = (z : ℝ)) (lo : 0 ≤ a) (hi : a ≤ 1) :
      a = 0 ∨ a = 1 := by
    have zlo : (0 : ℤ) ≤ z := by exact_mod_cast (show (0 : ℝ) ≤ (z : ℝ) by linarith)
    have zhi : z ≤ (1 : ℤ) := by exact_mod_cast (show (z : ℝ) ≤ (1 : ℝ) by linarith)
    have values : z = 0 ∨ z = 1 := by
      rcases lt_or_eq_of_le zhi with hz | hz
      · exact Or.inl (le_antisymm (Int.lt_add_one_iff.mp hz) zlo)
      · exact Or.inr hz
    rcases values with h | h <;> simp [eq, h]
  rcases binary_value _ z0 hz0 lower0 upper0 with h0 | h0 <;>
    rcases binary_value _ z1 hz1 lower1 upper1 with h1 | h1 <;>
    rcases binary_value _ z2 hz2 lower2 upper2 with h2 | h2 <;>
    linarith
