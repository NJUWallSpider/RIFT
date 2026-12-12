import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := none, upper := none, integer := false }]
  rows := [
    { lower := some ((3 / 2)), upper := none, entries := [
      (0, 1)] }]
  objective := [
      (0, 1)]
  offset := 0
  sense := .minimize

def bound : ℚ := (3 / 2 ^ 1)

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
