-- verified
by
  intro x feasible
  obtain ⟨columns, rows⟩ := feasible
  obtain ⟨a, ha⟩ := (columns 0 _ rfl).2 rfl
  obtain ⟨b, hb⟩ := (columns 1 _ rfl).2 rfl
  obtain ⟨c, hc⟩ := (columns 2 _ rfl).2 rfl
  have h01 := (rows { lower := some 1, upper := none, entries := [(0, 1), (1, 1)] }
    (by simp [Rift.Target.model])).1
  have h12 := (rows { lower := some 1, upper := none, entries := [(1, 1), (2, 1)] }
    (by simp [Rift.Target.model])).1
  have h02 := (rows { lower := some 1, upper := none, entries := [(0, 1), (2, 1)] }
    (by simp [Rift.Target.model])).1
  norm_num [Rift.Activity] at h01 h12 h02
  have sum_gt_one : (1 : ℝ) < x 0 + x 1 + x 2 := by
    linarith
  rw [ha, hb, hc] at sum_gt_one
  have int_sum_gt_one : (1 : ℤ) < a + b + c := by
    exact_mod_cast sum_gt_one
  have int_sum_ge_two : (2 : ℤ) ≤ a + b + c := by
    omega
  norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective,
    Rift.Mip.Objective, Rift.Activity]
  rw [ha, hb, hc]
  rw [← add_assoc]
  have real_sum_ge_two : ((2 : ℤ) : ℝ) ≤ ((a + b + c : ℤ) : ℝ) :=
    Int.cast_le.mpr int_sum_ge_two
  simpa only [Int.cast_ofNat, Int.cast_add] using real_sum_ge_two

