import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := some (0), upper := none, integer := false },
    { lower := some (0), upper := none, integer := false }]
  rows := [
    { lower := none, upper := some (3), entries := [
      (0, 1),
      (1, 2)] }]
  objective := [
      (0, (1 / 2)),
      (1, (1 / 4))]
  offset := (5 / 8)
  sense := .maximize

def bound : ℚ := (-17 / 2 ^ 3)

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
