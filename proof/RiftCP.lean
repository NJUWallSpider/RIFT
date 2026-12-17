import Std

/-! Feasibility of the supported CpModelProto subset. Negative Boolean
    references use the CP-SAT encoding -index-1. Domains are unions of
    inclusive intervals. Scheduling references are constraint positions. -/
namespace Rift.CP

abbrev Values := Nat → Int

structure Expr where
  vars : Array Nat
  coeffs : Array Int
  offset : Int
  deriving Inhabited, DecidableEq

def Expr.eval (e : Expr) (x : Values) : Int :=
  (e.vars.zip e.coeffs).foldl (fun v p => v + x p.1 * p.2) e.offset

inductive Body where
  | linear (e : Expr) (domain : Array Int)
  | bool_or (ls : Array Int)
  | bool_and (ls : Array Int)
  | exactly_one (ls : Array Int)
  | at_most_one (ls : Array Int)
  | interval (start size finish : Expr)
  | noOverlap (ids : Array Nat)
  | noOverlap2D (xs ys : Array Nat)
  | cumulative (capacity : Expr) (ids : Array Nat) (demands : Array Expr)
  | allDifferent (es : Array Expr)
  deriving Inhabited, DecidableEq

structure Row where
  guards : Array Int
  body : Body
  deriving Inhabited, DecidableEq

structure Model where
  domains : Array (Array Int)
  rows : Array Row
  deriving Inhabited, DecidableEq

def within (d : Array Int) (v : Int) : Prop :=
  ∃ i : Nat, 2*i+1 < d.size ∧ d[2*i]! ≤ v ∧ v ≤ d[2*i+1]!

def lit (x : Values) (l : Int) : Bool :=
  if l < 0 then x (-l-1).toNat == 0 else x l.toNat == 1

structure Interval where
  present : Bool
  start : Int
  finish : Int

def get (m : Model) (x : Values) (i : Nat) : Interval :=
  let r := m.rows[i]!
  match r.body with
  | .interval s _ e => ⟨r.guards.all (lit x), s.eval x, e.eval x⟩
  | _ => ⟨false, 0, 0⟩

def apart (a b : Interval) : Prop := a.finish ≤ b.start ∨ b.finish ≤ a.start

def holds (m : Model) (x : Values) (r : Row) : Prop :=
  r.guards.all (lit x) = true →
  match r.body with
  | .linear e d => within d (e.eval x)
  | .bool_or ls => ls.any (lit x) = true
  | .bool_and ls => ls.all (lit x) = true
  | .exactly_one ls => (ls.filter (lit x)).size = 1
  | .at_most_one ls => (ls.filter (lit x)).size ≤ 1
  | .interval s d e => 0 ≤ d.eval x ∧ s.eval x + d.eval x = e.eval x
  | .noOverlap ids => (ids.map (get m x)).toList.Pairwise fun a b =>
      a.present → b.present → apart a b
  | .noOverlap2D xs ys =>
      ((xs.map (get m x)).zip (ys.map (get m x))).toList.Pairwise fun a b =>
        a.1.present → a.2.present → b.1.present → b.2.present →
          apart a.1 b.1 ∨ apart a.2 b.2
  | .cumulative cap ids ds => ∀ t : Int,
      ((ids.map (get m x)).zip ds).foldl (fun v p =>
        if p.1.present && p.1.start ≤ t && t < p.1.finish then v + p.2.eval x else v) 0 ≤ cap.eval x
  | .allDifferent es => (es.map (fun e => e.eval x)).toList.Nodup

def feasible (m : Model) (x : Values) : Prop :=
  (∀ i : Fin m.domains.size, within m.domains[i] (x i)) ∧
  ∀ r ∈ m.rows, holds m x r

def infeasible (m : Model) : Prop := ¬ ∃ x, feasible m x

end Rift.CP
