-- verified
by
  apply Rift.Target.liftSlice
  intro x feasible
  have lower : ((1 : ℚ) : ℝ) ≤ x 188053 := feasible.1
  change ((1 : ℚ) : ℝ) ≤ ((1 : ℚ) : ℝ) * x 188053 + 0 + ((0 : ℚ) : ℝ)
  simpa only [Rat.cast_one, Rat.cast_zero, one_mul, add_zero] using lower
