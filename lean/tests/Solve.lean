import RIFT
import First
import Ranged

open RIFT

/-- The solver calls run only via lean --run. Return the receipt location for each solution. -/
def solveBoth {V : Type} (id : String) (m : Model V) (x y : V) (xy : Rat × Rat)
    (cost : Rat) : IO Unit := do
  let opts : SolveOptions := { seed := 7, relativeGap := some 0, absoluteGap := some 0 }
  for call in [HiGHS.solve m opts, CPSAT.solve m opts] do
    match ← call with
    | .error e => throw (IO.userError (toString e))
    | .ok r =>
      let result := r.raw
      unless result.status == .optimalReported && result.objective == some cost &&
          result.bestBound == some cost && result.value? m x == some xy.1 &&
          result.value? m y == some xy.2 do
        throw (IO.userError s!"unexpected {id} result {repr r}")
      IO.println s!"{id} {r.evidenceId}"

def main : IO Unit := do
  solveBoth "demand" Demand.base 0 1 (3, 0) 3
  solveBoth "first" First.base 0 1 (2, 1) 4
  solveBoth "ranged" Ranged.base Ranged.X Ranged.Y (3, 1) (27/4)
