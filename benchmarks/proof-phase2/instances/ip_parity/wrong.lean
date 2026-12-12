-- disproved
by
  let x : Rift.Assignment := fun i => ([4, 2] : List ℝ)[i]?.getD 0
  refine ⟨x, ?_, ?_⟩
  · constructor
    · intro i column hc
      obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hc
      have hsize : i < 2 := by simpa [Rift.Target.model] using hi
      have hindex : i = 0 ∨ i = 1 := by
        rcases Nat.lt_succ_iff_lt_or_eq.mp hsize with hone | hone
        · exact Or.inl (Nat.lt_one_iff.mp hone)
        · exact Or.inr hone
      rcases hindex with rfl | rfl
      · simp [Rift.Target.model] at hc
        subst column
        constructor
        · norm_num [Rift.Target.model, Rift.InBounds, x]
        · intro _
          exact ⟨4, by norm_num [x]⟩
      · simp [Rift.Target.model] at hc
        subst column
        constructor
        · norm_num [Rift.Target.model, Rift.InBounds, x]
        · intro _
          exact ⟨2, by norm_num [x]⟩
    · intro row hr
      simp [Rift.Target.model] at hr
      subst row
      all_goals norm_num [Rift.InBounds, Rift.Activity, x]
  · norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity, x]
