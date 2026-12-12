import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := some (3), upper := some (8), integer := true },
    { lower := some (0), upper := some (4), integer := true }]
  rows := [
    { lower := some (0), upper := some (0), entries := [
      (0, 1),
      (1, -2)] }]
  objective := [
      (0, 1)]
  offset := 0
  sense := .minimize

def bound : ℚ := 5

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
