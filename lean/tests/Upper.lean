import RIFT.Goals
import Mathlib.Tactic.NormNum
import Result

def expanded : RIFT.Sparse := ((false, 0), [("x", true, none, some 3, 1)], [])

-- A solver premise may establish a stronger upper bound than the selected b.
theorem rift_result (h : ∀ v, RIFT.feasible expanded v → v "x" ≤ 3) :
    RIFT.globalBound expanded b := by
  intro v hv
  simpa [expanded, RIFT.objective] using (h v hv).trans (by norm_num [b] : (3 : ℝ) ≤ b)

#check_rift_result
