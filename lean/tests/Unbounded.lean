import RIFT.Goals

def expanded : RIFT.Sparse := ((false, 0), [("x", false, none, none, 1)], [])

theorem rift_result : RIFT.unbounded expanded := by
  intro t
  refine ⟨fun _ => t + 1, ?_, ?_⟩
  · simp [RIFT.feasible, expanded, RIFT.columnOK]
  · simp [RIFT.objective, expanded]

#check_rift_result
