import Lean
import Lean.Replay

/- The search path contains only the host toolchain, pinned packages and staged RIFT.
   A submission is data for the kernel, never an import or a source of initializers. -/
open Lean

namespace Replay

structure Request where
  goal : String
  directory : String
  modules : Array String
  deriving FromJson

structure Trusted where
  state : ImportState
  imports : Array Import
  env : Environment

def load (modules : Array Name) (cache : Option Trusted := none) : IO Trusted := do
  let imports := modules.map fun m => { module := m : Import }
  let (_, state) ← (importModulesCore imports).run (cache.map (·.state) |>.getD default)
  let all := (cache.map (·.imports) |>.getD #[]) ++ imports
  let env ← finalizeImport state all {} 0 false false
  return { state, imports := all, env }

def fail {α} (code detail : String) : IO α :=
  throw <| IO.userError s!"{code}: {detail}"

abbrev Regions := IO.Ref (Array CompactedRegion)

unsafe def readObject (path : System.FilePath) (regions : Regions) : IO ModuleData := do
  let mut files := #[path]
  for level in [OLeanLevel.server, .private] do
    let file := level.adjustFileName path
    if ← file.pathExists then files := files.push file
  if files.size == 2 then
    fail "missing_module" s!"{path} requires both .olean.server and .olean.private"
  let parts ← readModuleDataParts files
  regions.modify fun rs => rs ++ parts.map Prod.snd
  let some (last, _) := parts.back? | fail "missing_module" path.toString
  if last.isModule && parts.size != 3 then
    fail "missing_module" s!"{path} requires .olean.server and .olean.private"
  return last

def nativeDecide (a : AxiomVal) : Bool := Id.run do
  let .str (.str (.str parent "_native") "native_decide") suffix := a.name | return false
  let ["ax", i, j] := suffix.splitOn "_" | return false
  unless !parent.isAnonymous && i.toNat?.isSome && j.toNat?.isSome &&
    a.levelParams.isEmpty && a.type.isAppOfArity `Eq 3 do return false
  let #[ty, lhs, rhs] := a.type.getAppArgs | return false
  return ty.isConstOf `Bool && rhs.isConstOf `Bool.true && lhs.isAppOfArity `Decidable.decide 2

-- Traverse checked declarations only. The submitted module's cached axiom
-- extension is never consulted. Unused declarations cannot authorize a proof.
def audit (env : Kernel.Environment) : IO (Array String) := do
  let mut seen : NameSet := {}
  let mut todo := [`solution]
  let mut native := #[]
  while !todo.isEmpty do
    let n := todo.head!
    todo := todo.tail!
    if seen.contains n then continue
    seen := seen.insert n
    let some ci := env.find? n | fail "missing_declaration" s!"{n}"
    if let .axiomInfo a := ci then
      if nativeDecide a then
        native := native.push n.toString
      else if ![`propext, `Quot.sound, `Classical.choice].contains n then
        fail "forbidden_axiom" s!"solution depends on {n}"
    for dep in ci.getUsedConstantsAsSet do
      unless seen.contains dep do todo := dep :: todo
  return native

def validate (kernel : Kernel.Environment) : IO (Array String) := do
  let some (.thmInfo thm) := kernel.find? `solution |
    fail "missing_theorem" "declare theorem solution : RIFT.Goal baseModel.denote"
  let some (.defnInfo model) := kernel.find? `baseModel |
    fail "missing_declaration" "expected def baseModel : RIFT.Model V"
  unless thm.levelParams.isEmpty && model.levelParams.isEmpty do
    fail "goal_mismatch" "solution and baseModel must be closed"
  let env := Environment.ofKernelEnv kernel
  let .ok ty := Kernel.whnf env {} model.type | fail "goal_mismatch" "invalid baseModel type"
  unless ty.isAppOfArity `RIFT.Model 1 do fail "goal_mismatch" s!"expected RIFT.Model V, got {ty}"
  let v := ty.appArg!
  let problem := mkApp2 (mkConst `RIFT.Model.denote) v (mkConst `baseModel)
  let expected := mkApp2 (mkConst `RIFT.Goal) (mkApp (mkConst `RIFT.Assignment) v) problem
  let .ok _ := Kernel.check env {} expected | fail "goal_mismatch" "invalid goal application"
  unless Kernel.isDefEqGuarded env {} expected thm.type do
    let hint := if thm.type.isForall then "Discharge all arguments and hypotheses. " else ""
    fail "goal_mismatch" s!"{hint}Expected RIFT.Goal baseModel.denote, got {toString thm.type |>.take 800}"
  audit kernel

unsafe def verify (req : Request) (cache : IO.Ref Trusted) (regions : Regions) : IO Json := do
  let t ← IO.monoMsNow
  let goal := req.goal.toName
  let root : System.FilePath := req.directory
  let mut modules : NameMap ModuleData := {}
  let mut imports : NameSet := {}
  let mut constants : Std.HashMap Name ConstantInfo := {}
  let mut owners : NameMap Name := {}
  for name in req.modules do
    let n := name.toName
    if modules.contains n then fail "duplicate_declaration" s!"duplicate module {n}"
    if n.getRoot == `RIFTGoal || (← (← searchPathRef.get).findWithExt "olean" n).isSome then
      fail "trusted_module_override" name
    let data ← readObject (root / (name.replace "." "/" ++ ".olean")) regions
    modules := modules.insert n data
    for imp in data.imports do imports := imports.insert imp.module
    for ci in data.constants do
      if let some prev := owners.find? ci.name then
        fail "duplicate_declaration" s!"{ci.name} in {prev} and {name}"
      owners := owners.insert ci.name n
      constants := constants.insert ci.name ci
  let mut trusted ← cache.get
  let mut extra := #[]
  for m in imports do
    if m.getRoot == `RIFTGoal then
      if m != goal then fail "stale_goal" s!"expected {goal}, found {m}"
    else if !modules.contains m && (trusted.env.getModuleIdx? m).isNone then
      unless (← (← searchPathRef.get).findWithExt "olean" m).isSome do
        fail "missing_module" s!"include {m}.olean"
      -- The cache outlives all compacted regions belonging to this submission.
      extra := extra.push (String.ofList m.toString.toList).toName
  let some owner := owners.find? `solution | fail "missing_theorem" "expected theorem solution"
  unless constants.contains `baseModel do fail "missing_declaration" "expected def baseModel"
  let mut seen : NameSet := {}
  let mut todo := [owner]
  while !todo.isEmpty do
    let name := todo.head!
    todo := todo.tail!
    if seen.contains name then continue
    seen := seen.insert name
    if let some data := modules.find? name then
      for imp in data.imports do todo := imp.module :: todo
  unless seen.contains goal do fail "stale_goal" s!"import {goal} in the solution"
  if !extra.isEmpty then
    trusted ← load extra (some trusted)
    cache.set trusted
  let goalData ← readObject (← findOLean goal) regions
  let mut goalDecls := {}
  for ci in goalData.constants do goalDecls := goalDecls.insert ci.name ci
  let base ← trusted.env.toKernelEnv.replay goalDecls
  for (n, _) in constants do
    if (base.find? n).isSome then fail "trusted_module_override" s!"declaration {n}"
  let t1 ← IO.monoMsNow
  let details := [("read_ms", toJson (t1-t)), ("dependencies", toJson req.modules),
    ("declarations", toJson constants.size)]
  let checked ← try base.replay constants catch ex =>
    return Json.mkObj <| [("error", toJson s!"kernel_rejected: {ex}"),
      ("kernel_ms", toJson ((← IO.monoMsNow)-t1))] ++ details
  let t2 ← IO.monoMsNow
  let result ← try
    pure ("native_axioms", toJson (← validate checked))
  catch ex =>
    pure ("error", toJson ex.toString)
  let t3 ← IO.monoMsNow
  return Json.mkObj <| [result, ("kernel_ms", toJson (t2-t1)),
    ("audit_ms", toJson (t3-t2))] ++ details

unsafe def respond (line : String) (cache : IO.Ref Trusted) : IO String := do
  let regions ← IO.mkRef #[]
  try
    let req ← IO.ofExcept (Json.parse line >>= fromJson?)
    return (← verify req cache regions).compress
  catch ex =>
    return (Json.mkObj [("error", toJson ex.toString)]).compress
  finally
    for r in (← regions.get).reverse do r.free

end Replay

unsafe def main : IO Unit := do
  initSearchPath (← findSysroot)
  let cache ← IO.mkRef (← Replay.load #[`RIFT, `Mathlib.Tactic.Linarith,
    `Mathlib.Tactic.NormNum, `Mathlib.Algebra.Order.BigOperators.Group.List])
  let input ← IO.getStdin
  let output ← IO.getStdout
  output.putStrLn "ready"
  output.flush
  repeat
    let line ← input.getLine
    if line.isEmpty then break
    output.putStrLn (← Replay.respond line cache)
    output.flush
