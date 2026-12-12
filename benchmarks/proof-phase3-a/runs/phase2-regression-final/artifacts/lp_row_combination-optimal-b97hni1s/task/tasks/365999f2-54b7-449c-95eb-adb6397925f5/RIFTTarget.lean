import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := some (0), upper := none, integer := false },
    { lower := some (0), upper := none, integer := false }]
  rows := [
    { lower := some (3), upper := none, entries := [
      (0, 1),
      (1, 1)] },
    { lower := some (4), upper := none, entries := [
      (0, 2),
      (1, 1)] }]
  objective := [
      (0, 3),
      (1, 2)]
  offset := 0
  sense := .minimize

def bound : ℚ := 7

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
