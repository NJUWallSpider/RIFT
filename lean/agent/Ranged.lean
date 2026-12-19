import RIFT

open RIFT
namespace Ranged

/-- Names and row order deliberately differ from the enumeration order in the MPS. -/
def names := #["Y", "X"]
abbrev Key := {s // s ∈ names.toList}
def X : Key := ⟨"X", by decide⟩
def Y : Key := ⟨"Y", by decide⟩

structure Data where
  items : Array (Key × Rat)
  profits : List (Key × Rat)
  offset : Rat

def input : Data where
  items := #[(Y, 1), (X, 1/2), (X, 3/2)]
  profits := [(X, 5), (Y, 1/2), (X, -7/2), (Y, 1), (Y, -1)]
  offset := 7/4

def generate (s : IndexSpace Key) (d : Data) : Model Key :=
  let capacity := Affine.sum d.items fun t => t.2 * Affine.var t.1
  let objective := .const d.offset + Affine.sum d.profits fun t => t.2 * Affine.var t.1
  let m := Model.make s
    (fun i => ⟨i.val, if i.val = "X" then .integer (.finite 0) (.finite 3) else .binary⟩)
    ⟨.max, objective⟩
  let m := m.addConstraint ⟨"CAPACITY", .le capacity (.const 7)⟩
  m.addConstraint ⟨"DEMAND", .range 3 (.var X + .var Y + .const 1) 5⟩

def base := generate (IndexSpace.ofArray names) input

end Ranged
