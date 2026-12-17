import Std
import RiftMPS
import Mathlib.Tactic.Linarith
import Mathlib.Tactic.Ring

set_option maxRecDepth 4096
namespace Util
section Lemmas
variable {α : Type}
@[simp] lemma zeroR (x : Nat) : x + 0 = x := by rfl
theorem idem (x : Nat) : 0 + x = x := by
  induction x with
  | zero => rfl
  | succ y ih => rw [Nat.add_succ, ih]
theorem diff (x y : Int) : x > y → 0 < x - y := by
  intro h
  have h' : x - y > 0 := by linarith
  exact h'
lemma comm (n : Nat) : (n + 1)^2 = n^2 + 2*n + 1 := by ring
theorem sanity : 1 < 3 := by decide +kernel
theorem arith (n : Nat) : (n+1)+(n+2) = n+n+3 := by simp +arith
theorem values (b : Bool) : b = true ∨ b = false := by
  cases b <;> aesop
theorem uniqueDecimal (s : String) (a b : Rat)
    (ha : Rift.decimal s = some a) (hb : Rift.decimal s = some b) : a = b := by
  unfold Rift.decimal at ha hb
  exact Option.some.inj (ha.symm.trans hb)
end Lemmas

class Sc (α : Type) where
  val : α → Nat

instance : Sc Nat where
  val a := a + 1

noncomputable def arbitrary : Nat := Classical.choice ⟨3⟩
theorem arb : arbitrary = arbitrary := by rfl

mutual
  def ev : Nat → Bool
    | 0 => true
    | k+1 => od k
  def od : Nat → Bool
    | 0 => false
    | k+1 => ev k
end
end Util
open Util
#check ev
#print Util.zeroR
set_option maxHeartbeats 500000 in
def verify (n : Nat) : Bool := ev (Sc.val n)

abbrev Count := Nat

structure Item where
  value : Count
  deriving DecidableEq, Repr, Inhabited, BEq, Hashable, Ord

inductive Tag where
  | endOfInput
  | item (i : Item)
  deriving DecidableEq, Repr

@[inline] def first (xs : Array Nat) (h : 0 < xs.size) : Nat :=
  xs[0]'(by omega)

@[noinline] def halve (n : Nat) : Nat :=
  if h : n > 1 then halve (n / 2) + 1 else 0
termination_by n
decreasing_by omega

private def total (xs : Array Nat) : Nat := Id.run do
  let mut sum := 0
  for x in xs do
    sum := sum + x
  return sum

def check (s : String) : Bool :=
  let a := #[halve 8]
  (first a (by simp [a]) == 3) && verify (total a) && valid { value := s.length }
where
  valid (i : Item) := decide (i.value > 0)
