import RiftMPS
open Rift
def main (args : List String) : IO Unit := do
  for f in args do
    let src ← IO.FS.readFile f
    match parseMPS src with
    | none => throw (IO.userError f)
    | some m => IO.println s!"{f} {m.rows.size} x {m.cols.size} offset {m.offset} integer {(m.cols.filter (·.integral)).size}"
