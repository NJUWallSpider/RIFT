import RIFTProof.Wire
import Lean.Util.CollectAxioms

open Lean

def main (args : List String) : IO UInt32 := do
  let target ← match args with
    | ["verified"] => pure `Rift.Target.Verified
    | ["disproved"] => pure `Rift.Target.Disproved
    | _ => throw (IO.userError "unknown proof polarity")
  -- Load only the controller-compiled target and its trusted imports.
  let env ← Rift.ProofWire.importTarget
  let value ← IO.FS.readFile "/input/value.json"
  let checked ← match Rift.ProofWire.replay env target value with
    | .ok verified => pure verified
    | .error error => throw (IO.userError error)
  let name := `Rift.Controller.certificate
  let (_, state) := ((CollectAxioms.collect name).run checked).run {}
  let allowed := #[`propext, `Classical.choice, `Quot.sound]
  for axiomName in state.axioms do
    unless allowed.contains axiomName do
      throw (IO.userError s!"proof depends on disallowed axiom {axiomName}")
  let receipt := Json.mkObj [
    ("schema", toJson (1 : Nat)),
    ("polarity", toJson args.head!),
    ("axioms", toJson (state.axioms.map toString))]
  IO.FS.writeFile "/result/verified.json" receipt.compress
  return 0
