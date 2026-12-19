import RIFT.Goals
import Mathlib.Tactic.NormNum

def expanded : RIFT.Sparse := ((true, 0), [], [("demand", "G", 1, [])])

theorem rift_result : RIFT.infeasible expanded := by
  norm_num [RIFT.infeasible, RIFT.feasible, expanded, RIFT.rowOK, RIFT.activity]

#check_rift_result
