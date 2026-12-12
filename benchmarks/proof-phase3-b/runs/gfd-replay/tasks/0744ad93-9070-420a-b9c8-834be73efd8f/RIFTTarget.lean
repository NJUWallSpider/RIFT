import RIFTModel_3e32d88e602c5196baff8f753a65f520695d8bec9157a12cebb52f671dcf8287
-- shared-model-source BLAKE3 c278acd2c265ed5d4235a9ed0ca39d1cf439916a91988dfe34759883416e3221

namespace Rift.Target
noncomputable section

def model : Mip := Rift.RIFTModel_3e32d88e602c5196baff8f753a65f520695d8bec9157a12cebb52f671dcf8287.model
def slice : ColumnSlice := Rift.RIFTModel_3e32d88e602c5196baff8f753a65f520695d8bec9157a12cebb52f671dcf8287.slice
def bound : ℚ := 1

def SliceVerified : Prop := slice.ValidLowerBound bound

theorem liftSlice (lowerBound : SliceVerified) : model.ValidLowerBound bound :=
  ColumnSlice.lifts Rift.RIFTModel_3e32d88e602c5196baff8f753a65f520695d8bec9157a12cebb52f671dcf8287.focusLookup Rift.RIFTModel_3e32d88e602c5196baff8f753a65f520695d8bec9157a12cebb52f671dcf8287.sameObjective lowerBound

def Verified : Prop := model.ValidLowerBound bound

def Disproved : Prop := ∃ x, model.Feasible x ∧ model.CanonicalObjective x < (bound : ℝ)

end
end Rift.Target
