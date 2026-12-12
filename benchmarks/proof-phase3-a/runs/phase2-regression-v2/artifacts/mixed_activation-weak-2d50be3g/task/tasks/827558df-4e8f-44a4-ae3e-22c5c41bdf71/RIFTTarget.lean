import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := some (0), upper := some (1), integer := true },
    { lower := some (0), upper := some ((1 / 2)), integer := false }]
  rows := [
    { lower := some (1), upper := none, entries := [
      (0, 1),
      (1, 1)] }]
  objective := [
      (0, 2),
      (1, 1)]
  offset := 0
  sense := .minimize

def bound : ℚ := (3 / 2 ^ 1)

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
