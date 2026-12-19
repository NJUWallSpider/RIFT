import Schedule
import Proofs

open RIFT
namespace CP

def checkStatus (call : IO (Except SolveError SolveReceipt)) (expected : SolveStatus) :
    IO SolveReceipt := do
  match ← call with
  | .error e => throw (IO.userError (toString e))
  | .ok r =>
    unless r.raw.status == expected do throw (IO.userError s!"expected {repr expected}, got {repr r.raw}")
    return r

def reject (call : IO (Except SolveError SolveReceipt)) (expected : String) : IO Unit := do
  match ← call with
  | .error e =>
    unless (toString e).contains expected do throw (IO.userError s!"unexpected error {e}")
  | .ok r => throw (IO.userError s!"accepted unsupported model {repr r}")

def tests : IO Unit := do
  let r ← checkStatus (CPSAT.solve schedule) .optimalReported
  unless r.raw.incumbent == some #[1,0,2,3] && r.raw.objective == some 5 do
    throw (IO.userError s!"wrong schedule {repr r.raw}")
  -- An active point strictly inside [0,2) violates NoOverlap, but consumes no capacity.
  let conflict := schedule.addConstraint ⟨"pointInside", .noOverlap #[t0, point]⟩
  discard <| checkStatus (CPSAT.solve conflict) .infeasibleReported
  let boundary := schedule.addConstraint ⟨"adjacent", .noOverlap #[t0, ⟨2, 0, 2, none⟩, t1]⟩
  discard <| checkStatus (CPSAT.solve boundary) .optimalReported
  let lp ← checkStatus (HiGHS.solve Proofs.maximize) .optimalReported
  unless lp.raw.objective == some (5/2) && lp.raw.bestBound == some (5/2) do throw (IO.userError "LP offset was lost")
  discard <| checkStatus (HiGHS.solve Proofs.ray) .unboundedReported
  discard <| checkStatus (HiGHS.solve Proofs.impossible) .infeasibleReported
  reject (HiGHS.solve (Proofs.oneColumn (.real .negInf (.finite (10^20))) .min)) "as infinite"
  reject (HiGHS.solve (Demand.base.withObjective ⟨.min, .const (1 / 10^400)⟩)) "underflow"
  reject (HiGHS.solve schedule) "unsupportedDomain"
  reject (HiGHS.solve (Demand.base.addConstraint ⟨"sort", .allDifferent #[.var 0, .var 1]⟩))
    "unsupportedConstraint"
  reject (CPSAT.solve Proofs.maximize) "continuous"
  reject (CPSAT.solve (Proofs.oneColumn (.integer .negInf .posInf) .min)) "unbounded"
  reject (CPSAT.solve (Demand.base.addConstraint ⟨"half", .ge (.var 0) (.const (1/2))⟩)) "int64"
  reject (CPSAT.solve (schedule.addConstraint ⟨"bad", .enforced yes (.interval t0)⟩))
    "unsupported enforcement"
  reject (HiGHS.solve Demand.base { threads := 0 }) "options"

end CP

def main : IO Unit := CP.tests
