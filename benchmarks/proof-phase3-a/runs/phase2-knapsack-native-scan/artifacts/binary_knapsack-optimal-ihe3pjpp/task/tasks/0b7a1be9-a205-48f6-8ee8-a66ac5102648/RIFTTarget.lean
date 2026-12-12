import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := some (0), upper := some (1), integer := true },
    { lower := some (0), upper := some (1), integer := true },
    { lower := some (0), upper := some (1), integer := true }]
  rows := [
    { lower := none, upper := some (4), entries := [
      (0, 3),
      (1, 2),
      (2, 2)] }]
  objective := [
      (0, 4),
      (1, 3),
      (2, 2)]
  offset := 0
  sense := .maximize

def bound : ℚ := -5

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
