import RiftCP
open Rift.CP

def x : Values := fun _ => 0
def c (n : Int) : Expr := ⟨#[], #[], n⟩
def slot (guards : Array Int) (start : Int) : Row :=
  ⟨guards, .interval (c start) (c 2) (c (start + 2))⟩
def m : Model := ⟨#[#[0,1]], #[slot #[] 0, slot #[] 1, slot #[0] 0, slot #[-1] 2]⟩

example : lit x (-1) = true := by decide +kernel
example : (get m x 2).present = false := by decide +kernel
example : (get m x 3).present = true := by decide +kernel
example : within #[0, 1, 4, 5] 4 := ⟨1, by decide⟩
example : holds m x ⟨#[], .bool_or #[-1]⟩ := by intro; decide +kernel
example : holds m x ⟨#[], .exactly_one #[0, -1]⟩ := by intro; decide +kernel
example : holds m x ⟨#[], .allDifferent #[c 1,c 2]⟩ := by intro; decide +kernel
example : holds m x ⟨#[], .noOverlap #[0,2,3]⟩ := by
  simp [holds, Rift.CP.get, m, x, slot, lit, apart, c, Expr.eval]
example : ¬ holds m x ⟨#[], .noOverlap2D #[0,1] #[0,1]⟩ := by
  simp [holds, Rift.CP.get, m, x, slot, lit, apart, c, Expr.eval]
example : ¬ holds m x ⟨#[], .cumulative (c 1) #[0,1] #[c 1,c 1]⟩ := by
  intro h
  have bad := h (by decide +kernel) 1
  revert bad
  decide +kernel
