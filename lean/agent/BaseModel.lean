import RIFT

open RIFT

variable {I : Type}

def demand (s : IndexSpace I) : Family (NamedConstraint I) :=
  Family.on (.fin 1) fun _ => ⟨"DEMAND", .ge (Affine.sum s fun i => Affine.var i) 3⟩

def build (s : IndexSpace I) (c : I → Rat) (name : I → String) : Model I where
  index := s
  column i := ⟨name i, .integer (.finite 0) (.finite 3)⟩
  objective := ⟨.min, Affine.sum s fun i => c i * Affine.var i⟩
  groups := #[demand s]

-- Bind this instance of min X + 2Y, X + Y ≥ 3, X,Y ∈ {0,1,2,3}.
def price (i : Fin 2) : Rat := if i.val = 0 then 1 else 2
def colName (i : Fin 2) := if i.val = 0 then "X" else "Y"
def baseModel := build (.fin 2) price colName
