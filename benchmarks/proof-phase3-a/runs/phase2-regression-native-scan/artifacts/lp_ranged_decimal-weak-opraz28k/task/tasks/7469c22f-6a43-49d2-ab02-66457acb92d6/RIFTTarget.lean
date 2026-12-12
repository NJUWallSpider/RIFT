import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := some (0), upper := none, integer := false }]
  rows := [
    { lower := some ((3 / 5)), upper := some ((4 / 5)), entries := [
      (0, (1 / 5))] }]
  objective := [
      (0, (1 / 10))]
  offset := (1 / 5)
  sense := .minimize

def bound : ℚ := (1 / 2 ^ 2)

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
