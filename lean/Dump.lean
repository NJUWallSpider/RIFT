import RIFT.Sparse
import Expand

private def showRatDuo (q : Rat) : String := s!"{q.num}/{q.den}"
private def showBoundDuo (q : Option Rat) : String := q.elim "inf" showRatDuo
def main : IO Unit := do
  let ((isMin, off), cols, rows) := (expanded : RIFT.Sparse)
  IO.FS.withFile "expanded.tsv" .write fun out => do
    out.putStrLn s!"O\t{isMin}\t{showRatDuo off}"
    for (name, integer, lo, hi, obj) in cols do
      out.putStrLn s!"C\t{name}\t{integer}\t{showBoundDuo lo}\t{showBoundDuo hi}\t{showRatDuo obj}"
    for (name, rel, b, terms) in rows do
      let xs := terms.map fun (col,k) => s!"{col}\t{showRatDuo k}"
      out.putStrLn (String.intercalate "\t" (["R", name, rel, showRatDuo b] ++ xs))
