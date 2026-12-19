import RIFT

open RIFT

-- min X + 2Y,  X + Y ≥ 3,  X,Y ∈ {0,1,2,3}.
def demand : Family (NamedConstraint (Fin 2)) :=
  Family.on (.fin 1) fun _ => ⟨"DEMAND", .ge (Affine.var 0 + Affine.var 1) 3⟩

def baseModel : Model (Fin 2) where
  index := .fin 2
  column i := ⟨if i.val = 0 then "X" else "Y", .integer (.finite 0) (.finite 3)⟩
  objective := ⟨.min, Affine.var 0 + (2 : Rat) * Affine.var 1⟩
  groups := #[demand]
