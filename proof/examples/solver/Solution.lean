import Goal
rift_fact "8c390d6b15706b6cd9a9b9835be6231c37b82db53ab553de3c0cee499b98f969"

open Rift
set_option maxRecDepth 8192
set_option maxHeartbeats 3000000

theorem solution : Goal := by
  intro infeasible
  let model := MPS.mk false #[⟨"X", true, some 0, some 2⟩]
    #[⟨"DEMAND", #[(0,1)], some 3, none⟩] #[(0,1)] 0
  refine ⟨model, by decide +kernel, rfl, ?_⟩
  rintro ⟨x, hx⟩
  apply infeasible
  refine ⟨x, ?_, ?_⟩
  · intro i
    have hi := hx.1 i
    rcases i with ⟨i, h⟩
    change i < 1 at h
    obtain rfl : i = 0 := by omega
    exact hi
  intro row hr
  simp [aux0] at hr
  subst row
  exact hx.2 model.rows[0] (by simp [model])
