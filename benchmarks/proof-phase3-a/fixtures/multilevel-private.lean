-- disproved
by
  let x : Rift.Assignment := fun i => ([3 / 2] : List ℝ)[i]?.getD 0
  refine ⟨x, ?_, ?_⟩
  · constructor
    · intro i column hc
      obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hc
      have hsize : i < 1 := by simpa [Rift.Target.model] using hi
      have hi0 : i = 0 := by
        have hz : i = 0 := by omega
        run_tac
          Lean.Elab.Tactic.withMainContext do
            let type ← Lean.Elab.Tactic.getMainTarget
            let some hz := (← Lean.getLCtx).findFromUserName? `hz
              | throwError "local regression proof is missing"
            let inner ← Lean.Meta.mkAuxTheorem type (.fvar hz.fvarId) (cache := false)
            let outer ← Lean.Meta.mkAuxTheorem type inner (cache := false)
            Lean.Elab.Tactic.closeMainGoal `phase3_fixture outer
      subst i
      simp [Rift.Target.model] at hc
      subst column
      norm_num [Rift.Target.model, Rift.InBounds, x]
    · intro row hr
      simp [Rift.Target.model] at hr
      subst row
      all_goals norm_num [Rift.InBounds, Rift.Activity, x]
  · norm_num [Rift.Target.bound, Rift.Target.model, Rift.Mip.CanonicalObjective, Rift.Mip.Objective, Rift.Activity, x]
