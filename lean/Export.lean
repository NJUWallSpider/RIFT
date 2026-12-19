/- The host runs this fixed program against freshly rebuilt, isolated modules.
It never calls the submitted module's main or any submitted serializer. -/
import Lean
import RIFT.Wire

open Lean Meta

private def origin (env : Environment) (n : Name) : Name :=
  (env.getModuleIdxFor? n).map (fun i => env.header.moduleNames[i.toNat]!) |>.getD .anonymous

private partial def audit (env : Environment) (localModules : Array Name) (n : Name)
    (seen : NameSet) : MetaM NameSet := do
  if seen.contains n then return seen
  let seen := seen.insert n
  if !localModules.contains (origin env n) then return seen
  let info ← getConstInfo n
  if info.isUnsafe || info.isPartial || isExtern env n ||
      (Compiler.getImplementedBy? env n).isSome then
    throwError "model depends on unsafe, partial, extern or implemented_by declaration {n}"
  if let .axiomInfo _ := info then throwError "untrusted axiom {n}"
  if let .opaqueInfo _ := info then throwError "opaque model dependency {n}"
  let mut result := seen
  for dep in info.getUsedConstantsAsSet do
    result ← audit env localModules dep result
  return result

private unsafe def exporter (modName decl : Name) (localModules : Array Name) : MetaM (IO Unit) := do
  let env ← getEnv
  unless origin env decl == modName do throwError "expected {decl} in module {modName}"
  let .defnInfo d ← getConstInfo decl | throwError "expected a model definition"
  unless d.levelParams.isEmpty && (← whnf d.type).isAppOfArity ``RIFT.Model 1 do
    throwError "expected a closed RIFT.Model value"
  for ax in ← collectAxioms decl do
    unless #[``propext, ``Classical.choice, ``Quot.sound].contains ax do
      throwError "unsupported axiom {ax} in {decl}"
  discard <| audit env localModules decl {}
  let expr ← mkAppM ``RIFT.Wire.exportModel #[.const decl []]
  evalExpr (IO Unit) (← mkAppM ``IO #[mkConst ``Unit]) expr

unsafe def main (args : List String) : IO Unit := do
  let mod :: decl :: deps := args | throw (IO.userError "expected module and declaration")
  let imports := #[{module := `RIFT.Wire}, {module := mod.toName}]
  -- Do not run submitted module initializers when producing the model stream.
  -- Imported declaration metadata is sufficient for the audit and evaluator.
  let env ← importModules imports {} (loadExts := false)
  let (action, _, _) ← (exporter mod.toName decl.toName ((mod :: deps).toArray.map String.toName)).toIO
    {fileName := "Export.lean", fileMap := default} {env}
  action
