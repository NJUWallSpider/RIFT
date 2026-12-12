-- disproved
by
  let x : Rift.Assignment := fun i => if i = 2 then 0 else 1
  refine ⟨x, ⟨?_, ?_⟩, ?_⟩
  · intro i column hcolumn
    match i with
    | 0 =>
      have h := Option.some.inj hcolumn
      subst column
      exact ⟨by norm_num [Rift.InBounds, x], fun _ => ⟨1, by norm_num [x]⟩⟩
    | 1 =>
      have h := Option.some.inj hcolumn
      subst column
      exact ⟨by norm_num [Rift.InBounds, x], fun _ => ⟨1, by norm_num [x]⟩⟩
    | 2 =>
      have h := Option.some.inj hcolumn
      subst column
      exact ⟨by norm_num [Rift.InBounds, x], fun _ => ⟨0, by norm_num [x]⟩⟩
    | i + 3 =>
      simp [Rift.Target.model] at hcolumn
  · intro row hrow
    simp [Rift.Target.model] at hrow
    rcases hrow with rfl | rfl | rfl <;>
      norm_num [Rift.InBounds, Rift.Activity, x]
  · norm_num [Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity,
      Rift.Target.model, Rift.Target.bound, x]
