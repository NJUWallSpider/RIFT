module
public import RIFT.Solver.Result

@[expose] public section
namespace RIFT.HiGHS

/-- Submit only the exact LP/MILP projection. CP leaves are rejected before IO. -/
def solve {V : Type} (m : Model V) (opts : SolveOptions := {}) :
    IO (Except SolveError SolveReceipt) := do
  match expandMIP m with
  | .error e => return .error (.model e)
  | .ok l => Solver.run .highs opts m.index.size (Wire.writeLinear · l)

end RIFT.HiGHS
