module
/- The host runs this fixed program against freshly rebuilt, isolated modules.
It never calls the submitted module's main or any submitted serializer. -/
import Lean
import RIFT.NativeChecks
import all Lean.Shell
import all Lean.Environment
import RIFT
meta import RIFT.Solver.Capture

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
  unless d.levelParams.isEmpty && (← whnf d.type).isAppOfArity ``RIFT.Model 1 do
    throwError "expected a closed RIFT.Model value"
  let mut approved : NameSet := {}
  for ax in ← collectAxioms decl do
    unless #[``propext, ``Classical.choice, ``Quot.sound].contains ax do
      let .axiomInfo a ← getConstInfo ax | throwError "expected axiom {ax}"
      unless RIFT.isNativeComputation a do throwError "unsupported axiom {ax} in {decl}"
      approved := approved.insert ax
  -- Approval covers the Boolean assertion only. Still audit its dependencies.
  discard <| audit env localModules decl {} approved
  let expr ← mkAppM ``RIFT.Wire.exportModel #[.const decl []]
  evalExpr (IO Unit) (← mkAppM ``IO #[mkConst ``Unit]) expr

-- Keep at most one linear body per frozen module snapshot. Substitute only
-- the outer constructor's parameters. Never unfold data, compare hashes of
-- expressions, or infer independence from samples of a column function.
private def layout? (env : Environment) (m : Expr) : Option (Array Expr) := do
  let .const n us := m.getAppFn | none
  let some (.defnInfo d) := env.find? n | none
  let body := ((d.value.instantiateLevelParams d.levelParams us).beta m.getAppArgs).consumeMData
  guard (body.isAppOfArity ``RIFT.Model.mk 5)
  let #[v, idx, _, obj, groups] := body.getAppArgs | none
  return #[v, idx, obj, groups]

private abbrev Cached := Option (Array Expr × RIFT.Wire.Body)

-- Recheck every application. Only the module environment is reused.
private unsafe def exportSolve (env : Environment) (locals : Array Name)
    (backend : String) (cache : Cached) : IO (Cached × Bool) := do
  let term ← IO.ofExcept <| Json.parse (← IO.FS.readFile ".model-0") >>= fromJson? (α := RIFT.Solver.Term)
  let model ← IO.ofExcept term.decode
  let layout := if backend == "highs" then layout? env model else none
  let native ← IO.ofExcept <| Json.parse (← IO.FS.readFile ".native") >>= fromJson? (α := Array String)
  let make : MetaM (IO (Cached × Bool)) := do
    -- Only the kernel's native computation allowlist for this request is valid.
    let mut approved : NameSet := {}
    for name in native do approved := approved.insert name.toName
    let mut seen : NameSet := {}
    for n in model.getUsedConstants do seen ← audit env locals n seen approved
    if let some key := layout then
      let expr ← mkAppM ``RIFT.Wire.writeInstance #[model]
      let emit ← evalExpr RIFT.Wire.Writer (mkConst ``RIFT.Wire.Writer) expr
      let prior := cache.bind fun (k, b) => if k == key then some b else none
      return do return ((← emit prior).map (key, ·), prior.isSome)
    let f ← match backend with
      | "highs" => pure ``RIFT.Wire.exportModel
      | "cpSat" => pure ``RIFT.CPSAT.exportModel
      | _ => throwError "unknown backend"
    let expr ← mkAppM f #[model]
    let act ← evalExpr (IO Unit) (← mkAppM ``IO #[mkConst ``Unit]) expr
    return do
      act
      return (none, false)
  let (action, _, _) ← make.toIO {fileName := "Export.lean", fileMap := default} {env}
  IO.FS.withFile "exports/model.jsonl" .write fun h => IO.withStdout (.ofHandle h) action

private unsafe def serve (locals : Array Name) (once : Option String) : IO Unit := do
  let imports := #[{module := `RIFT : Import}] ++ locals.map fun n => {module := n}
  let base : Array Import := #[imports[0]!]
  let (_, state) ← (importModulesCore base).run
  let input ← IO.getStdin
  let first ← match once with
    | some backend => pure backend
    | none => input.getLine
  if first.isEmpty then return
  let (_, state) ← (importModulesCore imports).run state
  let env ← finalizeImport state imports {} 0 true false
  if let some backend := once then
    discard <| exportSolve env locals backend none
    return
  let output ← IO.getStdout
  let mut cache := none
  let mut line := first
  repeat
    if line.isEmpty then break
    try
      let (next, hit) ← exportSolve env locals line.trimAscii.toString cache
      cache := next
      output.putStrLn (if hit then "reused" else "ok")
    catch e =>
      output.putStrLn (toJson e.toString).compress
      output.flush
      break
    output.flush
    line ← input.getLine

private def request : IO (List String) := do
  let input ← (← IO.getStdin).getLine
  IO.ofExcept (Json.parse input >>= fromJson? (α := List String))

-- A one-shot, isolated compiler. Only the environment for the exact plain
-- "import RIFT" header is prepared before submission. Never share this process
-- with an exporter, a different module, or another revision.
private unsafe def compileOne (dependent : Bool) : IO Unit := do
  enableInitializersExecution
  let ctx := Parser.mkInputContext "import RIFT\n" "<preload>"
  let (base, _, msgs) ← Parser.parseHeader ctx
  let opts := Elab.async.set {} true
  let baseImports := Elab.headerToImports base
  let (_, state) ← (importModulesCore baseImports).run
  let root ← if dependent then pure none else
    some <$> withImporting (finalizeImport state baseImports opts 0 true true)
  let [mod, file, obj] ← request | throw (IO.userError "expected source module")
  let input := Parser.mkInputContext (← IO.FS.readFile file) file
  let (header, parser, messages) ← Parser.parseHeader input
  if Elab.HeaderSyntax.isModule header || messages.hasErrors || msgs.hasErrors then return
  let imports := Elab.headerToImports header
  let env ← if let some root := root then do
    if imports != baseImports then return
    pure root
  else do
    -- Only reuse a preloaded prefix if the local dependency's compiled
    -- header has exactly that prefix. Otherwise use the stock frontend.
    if imports.size != baseImports.size || imports.pop != baseImports.pop then return
    let dep := imports.back!
    if dep.isMeta || dep.importAll then return
    let (_, all) ← (importModulesCore imports).run state
    let some data := all.moduleNameMap[dep.module]?.bind (·.mainModule?) | return
    if data.imports != baseImports then return
    withImporting (finalizeImport all imports opts 0 true true)
  let initial := Elab.Command.mkState (env.setMainModule mod.toName) messages opts
  let result ← Elab.IO.processCommands input parser initial
  let state := result.commandState
  for msg in state.messages.toList do IO.println (← msg.toString)
  if state.messages.hasErrors then throw (IO.userError "Lean compilation failed")
  writeModule state.env obj

public unsafe def main (args : List String) : IO Unit := do
  initSearchPath (← findSysroot)
  Lean.Internal.setMaxMemory (4096 * 1024 * 1024)
  Lean.Internal.setThreadStackSize (131072 * 1024)
  if args == ["--compile"] then return ← compileOne false
  if args == ["--compile-after"] then return ← compileOne true
  if let "--serve" :: modules := args then
    return ← serve (modules.toArray.map String.toName) none
  if let "--solve" :: backend :: modules := args then
    return ← serve (modules.toArray.map String.toName) (some backend)
  -- Load only trusted imports during the host rebuild. The compiler and
  -- exporter stay in separate sandboxes. No submitted initializer runs.
  let base : Array Import := #[{module := `RIFT}]
  let (_, state) ← (importModulesCore base).run
  let args ← if args == ["--wait"] then request else pure args
  let mod :: decl :: deps := args | throw (IO.userError "expected module and declaration")
  let model : Array Import := #[{module := mod.toName}]
  let (_, state) ← (importModulesCore model).run state
  let env ← finalizeImport state (base ++ model) {} 0 true false
  let (action, _, _) ← (exporter mod.toName decl.toName ((mod :: deps).toArray.map String.toName)).toIO
    {fileName := "Export.lean", fileMap := default} {env}
  action
