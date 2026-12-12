-- disproved
by
  let x : Rift.Assignment
    | 0 => 1
    | 1 => 1
    | _ => 0
  refine ⟨x, ⟨?_, ?_⟩, ?_⟩
  · intro i column h
    rcases i with _ | _ | _ | i
    all_goals simp [Rift.Target.model] at h
    all_goals subst column
    · exact ⟨by norm_num [Rift.InBounds, x], fun _ => ⟨1, by norm_num [x]⟩⟩
    · exact ⟨by norm_num [Rift.InBounds, x], fun _ => ⟨1, by norm_num [x]⟩⟩
    · exact ⟨by norm_num [Rift.InBounds, x], fun _ => ⟨0, by norm_num [x]⟩⟩
  · intro row h
    simp [Rift.Target.model] at h
    rcases h with rfl | rfl | rfl
    all_goals norm_num [Rift.InBounds, Rift.Activity, x]
  · norm_num [Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Target.model,
      Rift.Target.bound, Rift.Activity, x]
