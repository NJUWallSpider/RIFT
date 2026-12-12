import RIFTProof.Witness
import RIFTProof.PackedModel
import RIFTModel_2e14ff49a4b8b95173952fbbf2d107a1000ab082dc041e41a6c259b9a81525b0_w0
import RIFTModel_2e14ff49a4b8b95173952fbbf2d107a1000ab082dc041e41a6c259b9a81525b0_w1

namespace Rift.PackedData
noncomputable section
def columnTail17 : List (List Variable) := []
def columnTail16 := cols16 :: columnTail17
def columnTail15 := cols15 :: columnTail16
def columnTail14 := cols14 :: columnTail15
def columnTail13 := cols13 :: columnTail14
def columnTail12 := cols12 :: columnTail13
def columnTail11 := cols11 :: columnTail12
def columnTail10 := cols10 :: columnTail11
def columnTail9 := cols9 :: columnTail10
def columnTail8 := cols8 :: columnTail9
def columnTail7 := cols7 :: columnTail8
def columnTail6 := cols6 :: columnTail7
def columnTail5 := cols5 :: columnTail6
def columnTail4 := cols4 :: columnTail5
def columnTail3 := cols3 :: columnTail4
def columnTail2 := cols2 :: columnTail3
def columnTail1 := cols1 :: columnTail2
def columnTail0 := cols0 :: columnTail1
def rowTail1 : List (List Row) := []
def rowTail0 := rows0 :: rowTail1
def columnBlocks := columnTail0
def rowBlocks := rowTail0
def model : Mip where
  columns := columnBlocks.flatten
  rows := rowBlocks.flatten
  objective := [
      (0, 1)]
  offset := 0
  sense := .minimize

end
end Rift.PackedData
-- model data RIFTModel_2e14ff49a4b8b95173952fbbf2d107a1000ab082dc041e41a6c259b9a81525b0_w0 03d11f3813292e29cc54e76201273b009e8423722c18f692ce717b8ad1a912d2
-- model data RIFTModel_2e14ff49a4b8b95173952fbbf2d107a1000ab082dc041e41a6c259b9a81525b0_w1 f9c3f740050ad6d8d4f9ade8e829f14fa3a5e6f01485da68e74961524a77822d
namespace Rift.Target
noncomputable def model : Mip := Rift.PackedData.model
def bound : ℚ := 2

def witnessObjective : ℚ := 1
def witnessData : PrimalWitness := ⟨2051, #[], some (0x1, (.branch 0 (1) .empty .empty))⟩

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end Rift.Target
