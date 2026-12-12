import RIFTProof.Witness
import RIFTProof.Model

namespace Rift.Target

def model : Mip where
  columns := [
    { lower := some (0), upper := some (2), integer := true },
    { lower := some (0), upper := some (1), integer := true }]
  rows := [
    { lower := some (3), upper := none, entries := [
      (0, 1),
      (1, 1)] }]
  objective := [
      (0, 1),
      (1, 2)]
  offset := 0
  sense := .minimize

def bound : ℚ := 5

def witnessObjective : ℚ := 3
def witnessData : PrimalWitness := ⟨2, #[
  #[2, 1],
]⟩

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
