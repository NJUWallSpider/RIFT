-- disproved
by
  let x : Rift.Assignment := fun i =>
    match i with
    | 0 => 3 / 2
    | 1 => 0
    | n + 2 => 0
  refine ⟨x, ?_, ?_⟩
  · constructor
    · intro i column hc
      obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hc
      have hsize : i < 1 := by simpa [Rift.Target.model] using hi
      have hi0 : i = 0 := Nat.lt_one_iff.mp hsize
      subst i
      simp [Rift.Target.model] at hc
      subst column
      norm_num [Rift.Target.model, Rift.InBounds, x]
    · intro row hr
      simp [Rift.Target.model] at hr
      subst row
      norm_num [Rift.InBounds, Rift.Activity, x]
  · norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity, x]
