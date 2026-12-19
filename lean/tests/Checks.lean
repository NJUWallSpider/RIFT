import RIFT
import Demand
import Ranged

open RIFT
namespace Checks

/-- Exercise executable indexing, including a dependent family whose first fiber is empty. -/
def dep : IndexSpace (Σ i : Fin 4, Fin i.val) :=
  .sigma (.fin 4) (fun i => .fin i.val)

#guard dep.size == 6
#guard dep.enumerate.map (fun p => (p.1.val, p.2.val)) ==
  [(1,0), (2,0), (2,1), (3,0), (3,1), (3,2)]
#guard dep.enumerate.all (fun i => dep.decode (dep.encode i) == i)
#guard ((IndexSpace.fin 2).prod (.fin 3)).enumerate.length == 6
#guard ((IndexSpace.fin 2).sum (.fin 3)).enumerate.length == 5
#guard ((IndexSpace.ofList [9, 5, 2]).enumerate.map Subtype.val) == [9, 5, 2]
#guard ((IndexSpace.ofArray Ranged.names).enumerate.map Subtype.val) == ["Y", "X"]
#guard (IndexSpace.fin 0).enumerate.isEmpty

def row (c : Constraint (Fin 2)) := Demand.base.addConstraint ⟨"CHECK", c⟩
def rejected {V} (m : Model V) : Bool := (validate m).toOption.isNone

#guard !rejected Ranged.base
#guard !rejected Demand.base
#guard rejected { Demand.base with column := fun _ => ⟨"X", .binary⟩ }
#guard rejected { Demand.base with column := fun i => ⟨s!"X{i.val}\n", .binary⟩ }
#guard rejected { Demand.base with column := fun i => ⟨s!"X{i.val}", .finiteInt #[(2,1)]⟩ }
#guard rejected (Demand.base.addFamily Demand.demandRow)
#guard rejected (row (.boolOr #[⟨0,true⟩]))
#guard rejected (row (.table #[.var 0, .var 1] #[#[1]]))
#guard rejected (row (.element (.var 0) #[] (.var 1)))
#guard rejected (row (.noOverlap2D #[⟨0, 1, 1, none⟩] #[]))
#guard rejected (row (.cumulative #[] #[1] 1))
#guard rejected (row (.automaton #[.var 0] 0 #[2] #[(0,1,2), (0,1,3)]))
#guard rejected (row (.interval ⟨0, .const (1/2), 1, none⟩))
#guard (expandMIP (row (.allDifferent #[.var 0, .var 1]))).toOption.isNone
#guard (expandMIP (Ranged.base.addConstraint ⟨"DEMAND:lower", .eq (.var Ranged.X) 1⟩)).toOption.isNone

def terms : Affine (Fin 3) := ⟨5, #[(2,3), (0,5/7), (2,-3), (1,0), (0,2/7)]⟩
#guard terms.canonical.terms == #[(0, 1)]
#guard terms.canonical.constant == 5
#guard terms.homogeneous.constant == 0

-- Check both type errors, so these tests fail if the API silently accepts either expression.
example : True := by
  fail_if_success
    have _bad : Fin 2 := ⟨3, by decide⟩
  fail_if_success
    have _bad : Affine (Fin 2) := Affine.var (0 : Fin 2) * Affine.var (1 : Fin 2)
  trivial

end Checks
