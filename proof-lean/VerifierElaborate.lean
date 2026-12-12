import RIFTTarget
import RIFTProof.Wire

open Lean Lean.Elab Lean.Elab.Command Lean.Meta

set_option maxHeartbeats 2000000

private partial def hasForbiddenSyntax : Syntax → Bool
  | .atom _ token => token == "sorry" || token == "admit" || token == "native_decide"
  | .node _ _ children => children.any hasForbiddenSyntax
  | _ => false

elab "#rift_export " polarity:ident : command => do
  let target ← match polarity.getId with
    | `verified => pure `Rift.Target.Verified
    | `disproved => pure `Rift.Target.Disproved
    | _ => throwError "unknown proof polarity"
  let text ← liftIO <| IO.FS.readFile "/input/Candidate.term"
  let term ← ofExcept <| Parser.runParserCategory (← getEnv) `term text "Candidate.lean"
  if hasForbiddenSyntax term then
    throwError "sorry, admit and native_decide are forbidden in a proof candidate"
  let snapshot ← getEnv
  let data ← liftTermElabM do
    let value ← Term.elabTermEnsuringType term (some (mkConst target))
    Term.synthesizeSyntheticMVarsNoPostponing
    let value ← instantiateMVars value
    ofExcept <| Rift.ProofWire.encodePackage snapshot (← getEnv) value
  liftIO <| IO.FS.writeFile "/output/value.json" data
