-- verified
by
  intro x hx
  have hrow := (hx.2
    { lower := some (3 / 5), upper := some (4 / 5), entries := [(0, 1 / 5)] }
    (by simp [Rift.Target.model])).1
  norm_num [Rift.InBounds, Rift.Activity] at hrow
  norm_num [Rift.Target.bound, Rift.Mip.CanonicalObjective, Rift.Mip.Objective,
    Rift.Target.model, Rift.Activity]
  linarith only [hrow]
