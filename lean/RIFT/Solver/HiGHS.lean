module
public import RIFT.Solver.Result

@[expose] public section
namespace RIFT.HiGHS

/-- Submit the exact LP/MILP projection. CP leaves are rejected before solving. -/
def solve {V : Type} (m : Model V) (opts : SolveOptions := {})
    (origin : Solver.Origin m := by riftCaptureModel) : IO (Except SolveError SolveReceipt) := do
  if (← IO.getEnv "RIFT_SOLVER_SERVICE").isSome then
    return ← Solver.managed .highs m opts origin
  match expandMIP m with
  | .error e => return .error (.model e)
  | .ok l => Solver.run .highs opts m.index.size (Wire.writeLinear · l)

end RIFT.HiGHS
