-- verified
by
  apply Rift.Target.liftSlice
  intro x hx
  change ((1 : ℚ) : ℝ) ≤ x 188053 ∧ x 188053 ≤ ((126080 : ℚ) : ℝ) at hx
  change ((1 : ℚ) : ℝ) ≤ Rift.Activity [(188053, (1 : ℚ))] x + ((0 : ℚ) : ℝ)
  simpa [Rift.Activity] using hx.1
