import RiftMPS
import Lean.Data.Json
open Lean Rift

private def number (r : Rat) := Json.arr #[toJson r.num, toJson r.den]
private def limit (q : Option Rat) := q.elim Json.null number

/-- Solver Broker consumes precisely the linear feasibility system from Lean. -/
def main (args : List String) : IO Unit := do
  for path in args do
    let some m := parseMPS (← IO.FS.readFile path)
      | throw (IO.userError "unsupported auxiliary MPS")
    let cols := m.cols.map fun c => Json.arr #[toJson c.integral, limit c.lo, limit c.hi]
    let rows := m.rows.map fun r => Json.arr #[limit r.lo, limit r.hi,
      .arr (r.terms.map fun (i, a) => Json.arr #[toJson i, number a])]
    IO.println (Json.arr #[.arr cols, .arr rows]).compress
