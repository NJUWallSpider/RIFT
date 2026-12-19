import RIFT.Goals
import Mathlib.Tactic.NormNum
import Result

def expanded : RIFT.Sparse := ((true, 4), [], [])

theorem rift_result : RIFT.globalBound expanded b := by
  intro v _
  norm_num [RIFT.objective, expanded, b]

#check_rift_result
