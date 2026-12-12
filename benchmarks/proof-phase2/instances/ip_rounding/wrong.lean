-- disproved
by
  let x : Rift.Assignment := fun i => ([2] : List ℝ)[i]?.getD 0
  refine ⟨x, ?_, ?_⟩
  · constructor
    · intro i column hc
      obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hc
      have hsize : i < 1 := by simpa [Rift.Target.model] using hi
      have hi0 : i = 0 := Nat.lt_one_iff.mp hsize
      subst i
      simp [Rift.Target.model] at hc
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
