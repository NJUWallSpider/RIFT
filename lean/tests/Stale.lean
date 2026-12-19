import RIFT.Goals
import Mathlib.Tactic.NormNum
import Result

def expanded : RIFT.Sparse := ((true, 4), [], [])
def previous : ℚ := 4

-- This is still a true bound, but the agent selected a different target.
theorem rift_result : RIFT.globalBound expanded previous := by
  intro v _
  norm_num [RIFT.objective, expanded, previous]

/-- error: use the current b from Result.lean -/
#guard_msgs in
#check_rift_result
