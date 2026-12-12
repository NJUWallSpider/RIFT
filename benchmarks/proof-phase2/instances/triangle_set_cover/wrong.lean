-- disproved
by
  let x : Rift.Assignment := fun i => ([1, 1, 0] : List ℝ)[i]?.getD 0
  refine ⟨x, ?_, ?_⟩
  · constructor
    · intro i column hc
      obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hc
      have hsize : i < 3 := by simpa [Rift.Target.model] using hi
      have hindex : i = 0 ∨ i = 1 ∨ i = 2 := by
        rcases Nat.lt_succ_iff_lt_or_eq.mp hsize with htwo | htwo
        · rcases Nat.lt_succ_iff_lt_or_eq.mp htwo with hone | hone
          · exact Or.inl (Nat.lt_one_iff.mp hone)
          · exact Or.inr (Or.inl hone)
        · exact Or.inr (Or.inr htwo)
      rcases hindex with rfl | rfl | rfl
      · simp [Rift.Target.model] at hc
        subst column
        constructor
        · norm_num [Rift.Target.model, Rift.InBounds, x]
        · intro _
          exact ⟨1, by norm_num [x]⟩
      · simp [Rift.Target.model] at hc
        subst column
        constructor
        · norm_num [Rift.Target.model, Rift.InBounds, x]
        · intro _
          exact ⟨1, by norm_num [x]⟩
      · simp [Rift.Target.model] at hc
        subst column
        constructor
        · norm_num [Rift.Target.model, Rift.InBounds, x]
        · intro _
          exact ⟨0, by norm_num [x]⟩
    · intro row hr
      simp [Rift.Target.model] at hr
      rcases hr with rfl | rfl | rfl
      all_goals norm_num [Rift.InBounds, Rift.Activity, x]
  · norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity, x]
