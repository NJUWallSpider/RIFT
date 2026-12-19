/- The host runs this fixed program against freshly rebuilt, isolated modules.
It never calls the submitted module's main or any submitted serializer. -/
import Lean
import RIFT.NativeChecks
-- Load the modeling library once, together with the isolated model environment.
import RIFT.Solver.Capture

open Lean Meta

private def origin (env : Environment) (n : Name) : Name :=
  (env.getModuleIdxFor? n).map (fun i => env.header.moduleNames[i.toNat]!) |>.getD .anonymous

private partial def audit (env : Environment) (localModules : Array Name) (n : Name)
    (seen approved : NameSet) : MetaM NameSet := do
  if seen.contains n then return seen
  let seen := seen.insert n
  if !localModules.contains (origin env n) then return seen
  let info ← getConstInfo n
  if info.isUnsafe || info.isPartial || isExtern env n ||
      (Compiler.getImplementedBy? env n).isSome then
    throwError "model depends on unsafe, partial, extern or implemented_by declaration {n}"
  if let .axiomInfo _ := info then
    unless approved.contains n do throwError "untrusted axiom {n}"
  if let .opaqueInfo _ := info then throwError "opaque model dependency {n}"
  let mut result := seen
  for dep in info.getUsedConstantsAsSet do
    result ← audit env localModules dep result approved
  return result

private unsafe def exporter (modName decl : Name) (localModules : Array Name) : MetaM (IO Unit) := do
  let env ← getEnv
  unless origin env decl == modName do throwError "expected {decl} in module {modName}"
  let .defnInfo d ← getConstInfo decl | throwError "expected a model definition"
  unless d.levelParams.isEmpty && (← whnf d.type).isAppOfArity `RIFT.Model 1 do
    throwError "expected a closed RIFT.Model value"
  let mut approved : NameSet := {}
  for ax in ← collectAxioms decl do
    unless #[``propext, ``Classical.choice, ``Quot.sound].contains ax do
      let .axiomInfo a ← getConstInfo ax | throwError "expected axiom {ax}"
      unless RIFT.isNativeComputation a do throwError "unsupported axiom {ax} in {decl}"
      approved := approved.insert ax
  -- Approval covers the Boolean assertion only. Still audit its dependencies.
  discard <| audit env localModules decl {} approved
  let expr ← mkAppM `RIFT.Wire.exportModel #[.const decl []]
  evalExpr (IO Unit) (← mkAppM ``IO #[mkConst ``Unit]) expr

-- A managed solve runs one expansion of the application emitted by the
-- kernel. Only this isolated process imports the frozen custom objects.
private unsafe def exportSolve (backend : String) (locals : Array Name) : IO Unit := do
  let imports := #[{module := `RIFT : Import}] ++ locals.map fun n => {module := n}
  let env ← importModules imports {} (loadExts := false)
  let term ← IO.ofExcept <| Json.parse (← IO.FS.readFile ".model-0") >>= fromJson? (α := RIFT.Solver.Term)
  let model ← IO.ofExcept term.decode
  let native ← IO.ofExcept <| Json.parse (← IO.FS.readFile ".native") >>= fromJson? (α := Array String)
  let f ← match backend with
    | "highs" => pure `RIFT.Wire.exportModel
    | "cpSat" => pure `RIFT.CPSAT.exportModel
    | _ => throw (IO.userError "unknown backend")
  let make : MetaM (IO Unit) := do
    -- Only native computation axioms approved by the host can be present.
    let mut approved : NameSet := {}
    for name in native do approved := approved.insert name.toName
    let mut seen : NameSet := {}
    for n in model.getUsedConstants do seen ← audit env locals n seen approved
    let expr ← mkAppM f #[model]
    evalExpr (IO Unit) (← mkAppM ``IO #[mkConst ``Unit]) expr
  let (action, _, _) ← make.toIO {fileName := "Export.lean", fileMap := default} {env}
  IO.FS.withFile "exports/model.jsonl" .write fun h => IO.withStdout (.ofHandle h) action

unsafe def main (args : List String) : IO Unit := do
  if let "--solve" :: backend :: modules := args then
    return ← exportSolve backend (modules.toArray.map String.toName)
  let mod :: decl :: deps := args | throw (IO.userError "expected module and declaration")
  let imports := #[{module := `RIFT.Wire}, {module := mod.toName}]
  -- Do not run submitted module initializers when producing the model stream.
  -- Imported declaration metadata is sufficient for the audit and evaluator.
  let env ← importModules imports {} (loadExts := false)
  let (action, _, _) ← (exporter mod.toName decl.toName ((mod :: deps).toArray.map String.toName)).toIO
    {fileName := "Export.lean", fileMap := default} {env}
  action
