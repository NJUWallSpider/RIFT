import BaseModel

open RIFT

-- lean --run Solve.lean highs    or    lean --run Solve.lean cp-sat
def main (args : List String) : IO Unit := do
  let opts : SolveOptions := { timeLimitMs := 30000, threads := 1 }
  let answer ← match args with
    | ["highs"] => HiGHS.solve baseModel opts
    | ["cp-sat"] => CPSAT.solve baseModel opts
    | _ => throw (IO.userError "choose highs or cp-sat")
  match answer with
  | .error e => throw (IO.userError (toString e))
  | .ok r =>
    IO.println s!"status={repr r.raw.status} objective={repr r.raw.objective} bound={repr r.raw.bestBound}"
    IO.println r.evidenceId
