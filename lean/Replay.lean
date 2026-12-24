import Lean
import Lean.Replay
import RIFT.NativeChecks
import RIFT.Solver.Capture

/- The search path contains only the host toolchain, pinned packages and staged RIFT.
   A submission is data for the kernel, never an import or a source of initializers. -/
open Lean

namespace Replay

structure Request where
  goal : String
  directory : String
  modules : Array String
  binding : Option String := none
  directInput : Option Bool := none
  solverOnlyLean : Option Bool := none
  model : Option RIFT.Solver.Term := none
  cachedRoots : Option (Array (Array String)) := none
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

-- Traverse checked declarations only. The submitted module's cached axiom
-- extension is never consulted. Unused declarations cannot authorize a proof.
def audit (env : Kernel.Environment) (roots : List Name := [`solution]) : IO (Array String) := do
  let mut seen : NameSet := {}
  let mut todo := roots
  let mut native := #[]
  while !todo.isEmpty do
    let n := todo.head!
    todo := todo.tail!
    if seen.contains n then continue
    seen := seen.insert n
    let some ci := env.find? n | fail "missing_declaration" s!"{n}"
    if let .axiomInfo a := ci then
      if RIFT.isNativeComputation a then
        native := native.push n.toString
      else if ![`propext, `Quot.sound, `Classical.choice].contains n then
        fail "forbidden_axiom" s!"solution depends on {n}"
    for dep in ci.getUsedConstantsAsSet do
      unless seen.contains dep do todo := dep :: todo
  return native

-- Interpret literals and casts only with the standard instances. The type alone
-- would also match a user-defined OfNat or division operation.
partial def exactNumber (e : Expr) : Option Rat := do
  let e := e.consumeMData
  let args := e.getAppArgs
  let some op := e.getAppFn.constName? | none
  if op == `Rat.cast || op == `Int.cast || op == `Nat.cast then
    let #[ty, inst, value] := args | none
    guard (ty.isConstOf `Real)
    guard (inst.isConstOf (if op == `Rat.cast then `Real.instRatCast
      else if op == `Int.cast then `Real.instIntCast else `Real.instNatCast))
    return ← exactNumber value
  if op == `OfNat.ofNat then
    let #[ty, n, inst] := args | none
    let k ← n.rawNatLit?
    let inst := inst.consumeMData
    if ty.isConstOf `Rat && inst.isAppOfArity `Rat.instOfNat 1 then return k
    if ty.isConstOf `Nat && inst.isAppOfArity `instOfNatNat 1 then return k
    if ty.isConstOf `Int && inst.isAppOfArity `instOfNat 1 then return k
    guard (ty.isConstOf `Real)
    if k < 2 then
      guard (inst.isAppOfArity (if k == 0 then `Zero.toOfNat0 else `One.toOfNat1) 2 &&
        inst.appArg!.isConstOf (if k == 0 then `Real.instZero else `Real.instOne))
    else
      guard (inst.isAppOfArity `instOfNatAtLeastTwo 4 &&
        inst.getAppArgs[2]!.isConstOf `Real.instNatCast)
    return k
  if op == `OfScientific.ofScientific then
    let #[ty, inst, n, neg, exp] := args | none
    guard ((ty.isConstOf `Real && inst.isAppOfArity `NNRatCast.toOfScientific 2 &&
      inst.appArg!.isConstOf `Real.instNNRatCast) ||
      (ty.isConstOf `Rat && inst.isConstOf `Rat.instOfScientific))
    let m := ((← n.rawNatLit?) : Rat)
    let k ← exp.rawNatLit?
    guard (k ≤ 4096)
    if neg.isConstOf `Bool.true then return m / (10 ^ k : Nat)
    guard (neg.isConstOf `Bool.false)
    return m * (10 ^ k : Nat)
  if op == `Neg.neg then
    let #[_, inst, a] := args | none
    guard (inst.isConstOf `Real.instNeg || inst.isConstOf `Rat.instNeg || inst.isConstOf `Int.instNegInt)
    return -(← exactNumber a)
  let #[_, _, _, inst, a, b] := args | none
  let x ← exactNumber a
  let y ← exactNumber b
  let binary (name realInst ratInst : Name) :=
    inst.isAppOfArity name 2 && (inst.appArg!.isConstOf realInst || inst.appArg!.isConstOf ratInst)
  if op == `HDiv.hDiv && inst.isAppOfArity `instHDiv 2 && y != 0 then
    let div := inst.appArg!
    guard (div.isConstOf `Rat.instDiv || (div.isAppOfArity `DivInvMonoid.toDiv 2 &&
      div.appArg!.isConstOf `Real.instDivInvMonoid))
    return x / y
  if op == `HAdd.hAdd && binary `instHAdd `Real.instAdd `Rat.instAdd then return x + y
  if op == `HSub.hSub && binary `instHSub `Real.instSub `Rat.instSub then return x - y
  if op == `HMul.hMul && binary `instHMul `Real.instMul `Rat.instMul then return x * y
  none

structure Premise where
  kind : String
  required : Option String
  deriving ToJson

def premise (e : Expr) (i : Nat) : IO (Premise × Expr) := do
  let e := e.consumeMData
  let bad {α : Type} (why : String) : IO α :=
    fail "goal_mismatch" s!"premise {i}: {why}"
  let (kind, required) ← if e.isAppOfArity `RIFT.IsLowerBound 3 then do
    let some q := exactNumber e.appArg! | bad "use an exact real numeral or fraction for the bound"
    pure ("lower_bound", some s!"{q.num}/{q.den}")
  else if e.isAppOfArity `RIFT.IsInfeasible 2 then pure ("infeasible", none)
  else if e.isAppOfArity `RIFT.IsUnboundedBelow 2 then pure ("unbounded", none)
  else bad "expected IsLowerBound, IsInfeasible or IsUnboundedBelow on a closed model"
  let p := e.getAppArgs[1]!.consumeMData
  unless p.isAppOfArity `RIFT.Model.denote 2 do bad "expected m.denote"
  return (⟨kind, required⟩, p.appArg!.consumeMData)

-- Candidate values are deliberately limited to small, closed scalar expressions.
-- This is separate from parsing a claimed bound. A candidate never authorizes
-- an argument without a kernel check against the original term.
private def scalarNumber (e : Expr) (fuel : Nat := 16) : Option Rat := do
  let fuel+1 := fuel | none
  let e := e.consumeMData
  if let some k := e.rawNatLit? then return k
  if let some q := exactNumber e then return q
  let #[_, _, _, _, a, b] := e.getAppArgs | none
  let some op := e.getAppFn.constName? | none
  guard ([`HAdd.hAdd, `HSub.hSub, `HMul.hMul].contains op)
  let x ← scalarNumber a fuel
  let y ← scalarNumber b fuel
  return if op == `HAdd.hAdd then x + y else if op == `HSub.hSub then x - y else x * y

private def scalarLiteral (ty e : Expr) : Option Expr := do
  if ty.isConstOf `Bool && (e.isConstOf `Bool.true || e.isConstOf `Bool.false) then return e
  if ty.isConstOf `String && e.isLit then return e
  if ty.isAppOfArity `Fin 1 then
    let n := (← scalarNumber ty.appArg!).num.toNat
    let k ← if e.isAppOfArity `Fin.mk 3 || e.isAppOfArity `OfNat.ofNat 3 then
      scalarNumber e.getAppArgs[1]!
    else none
    if h : 0 < n then return toExpr (⟨k.num.toNat % n, Nat.mod_lt _ h⟩ : Fin n)
    none
  guard (ty.isConstOf `Nat || ty.isConstOf `Int || ty.isConstOf `Rat)
  let q ← scalarNumber e
  return if ty.isConstOf `Rat then toExpr q
    else if ty.isConstOf `Nat then toExpr q.num.toNat else toExpr q.num

partial def normalizeArg (env : Environment) (e : Expr) : Expr := Id.run do
  let e := e.consumeMData
  let literal := match e with
    | .const n [] => match env.find? n with
      | some (.defnInfo d) => d.value.consumeMData
      | _ => e
    | _ => e
  let v ← if literal.isAppOfArity `Option.some 2 then
      pure (mkApp literal.appFn! (normalizeArg env literal.appArg!))
    else if literal.isAppOfArity `Prod.mk 4 then
      pure (mkApp2 literal.appFn!.appFn! (normalizeArg env literal.appFn!.appArg!)
        (normalizeArg env literal.appArg!))
    else if literal.isAppOfArity `Option.none 1 then pure literal
    else
      let .ok ty := Kernel.check env {} e | return e
      let some v := scalarLiteral ty literal | return e
      pure v
  if e == v || ((Kernel.check env {} v).isOk && Kernel.isDefEqGuarded env {} e v) then return v
  return e

-- Diagnostic only. Never use the human-readable summary as an identity.
private def modelSummary (m : Expr) : String :=
  let head := toString (m.getAppFn.constName?.getD .anonymous)
  let args := m.getAppArgs.map fun a =>
    if let some q := exactNumber a then toString q
    else if let some n := a.constName? then toString n
    else if let .lit (.strVal s) := a then reprStr (s.take 48).toString
    else "…"
  (String.intercalate " " (head :: args.toList)).take 160 |>.toString

-- Only the checked definitions reachable from the model matter. Proof edits
-- and unrelated declarations in the same module do not change this identity.
unsafe def saveClosure (base checked : Kernel.Environment) (roots : Array Name)
    (dest : System.FilePath) : IO Unit := do
  let mut seen : NameSet := {}
  let mut todo := roots.toList
  let mut decls := #[]
  while !todo.isEmpty do
    let n := todo.head!
    todo := todo.tail!
    if seen.contains n then continue
    seen := seen.insert n
    if (base.find? n).isSome then continue
    let some ci := checked.find? n | fail "missing_declaration" s!"model dependency {n}"
    decls := decls.push ci
    for dep in ci.getUsedConstantsAsSet do todo := dep :: todo
  let sorted := decls.qsort fun a b => Name.quickLt a.name b.name
  discard <| CompactedRegion.save dest `RIFTModelKey sorted #[] none

-- The application and its declaration closure are separate so a batch of
-- instances of one constructor serializes large shared data only once.
unsafe def identities (base checked : Kernel.Environment) (root : System.FilePath)
    (models : Array Expr) (cached : Option (Array (Array String)) := none) :
    IO (Array Nat × Array String) := do
  let env := Environment.ofKernelEnv checked
  let mut groups : Std.HashMap (Array Name) Nat := {}
  let mut ids := #[]
  let mut summaries := #[]
  for m in models, i in [:models.size] do
    let value := mkAppN m.getAppFn (m.getAppArgs.map (normalizeArg env))
    summaries := summaries.push (modelSummary value)
    let term := RIFT.Solver.Term.encode value
    let .ok decoded := term.decode | fail "model_identity" s!"model {i+1}: use a named definition with closed arguments"
    unless decoded == value do
      unless (Kernel.check env {} decoded).isOk && Kernel.isDefEqGuarded env {} decoded value do
        fail "model_identity" "cannot represent this model application exactly"
    IO.FS.writeFile (root / s!".model-{i}") (toJson term).compress
    let roots := (decoded.getUsedConstants.filter fun n => (base.find? n).isNone).qsort Name.quickLt
    if let some group := groups[roots]? then
      ids := ids.push group
      continue
    groups := groups.insert roots i
    ids := ids.push i
    -- Only registration gets a cache, restricted by the host to byte-identical
    -- module archives. Proofs always derive their own declaration closure.
    if let some known := cached then
      unless roots.all (fun n => n.toString.toName == n) do
        fail "model_identity" "cannot represent model dependency names"
      let names := roots.map (fun n => n.toString)
      IO.FS.writeFile (root / ".roots") (toJson names).compress
      if known.contains names then continue
    saveClosure base checked roots (root / s!".deps-{i}")
  return (ids, summaries)

-- Traverse submitted dependencies from solution. Solver model definitions are
-- identified from the actual typed premises, not from module or file names.
private def checkPlain (base checked : Kernel.Environment) (models : Array Expr) : IO Unit := do
  let mut aux : NameSet := {}
  let mut pending := models.toList.flatMap fun e => e.getUsedConstants.toList
  while !pending.isEmpty do
    let n := pending.head!
    pending := pending.tail!
    if aux.contains n || (base.find? n).isSome then continue
    aux := aux.insert n
    if let some ci := checked.find? n then
      for dep in ci.getUsedConstantsAsSet do pending := dep :: pending
  let mut seen : NameSet := {}
  let mut todo := [`solution, `baseModel]
  while !todo.isEmpty do
    let n := todo.head!
    todo := todo.tail!
    if seen.contains n then continue
    seen := seen.insert n
    let some ci := checked.find? n | fail "missing_declaration" s!"{n}"
    for dep in ci.getUsedConstantsAsSet do
      if dep.getRoot == `RIFT then
        if models.isEmpty then
          fail "solver_only_lean" s!"{n} uses {dep} without a solver premise"
        -- Only auxiliary model construction and the meaning of the supplied
        -- solver facts may use RIFT. No library transfer or proof lemmas.
        let key := dep.toString
        let equation := key.contains ".eq_" || key.endsWith ".eq_def" ||
          key.contains ".match_" || key.endsWith ".congr_simp"
        if let some (.thmInfo _) := base.find? dep then
          unless equation do
            fail "solver_only_lean" s!"{n} uses a RIFT theorem {dep}"
        if [`RIFT.Relaxation, `RIFT.Internal, `RIFT.LinearModel, `RIFT.FlatModel,
            `RIFT.expandMIP, `RIFT.Model.reindex, `RIFT.Affine.canonical,
            `RIFT.Affine.mergeTerm, `RIFT.Domain.linearize].any (fun p => p.isPrefixOf dep) then
          fail "solver_only_lean" s!"{n} uses a RIFT proof utility {dep}"
        unless aux.contains n do
          let semantic := [`RIFT.IsLowerBound, `RIFT.IsInfeasible, `RIFT.IsUnboundedBelow,
            `RIFT.Assignment, `RIFT.Problem, `RIFT.Model, `RIFT.ColumnSpec, `RIFT.Family,
            `RIFT.IndexSpace, `RIFT.Affine, `RIFT.Objective, `RIFT.Sense, `RIFT.Domain,
            `RIFT.LowerBound, `RIFT.UpperBound, `RIFT.NamedConstraint, `RIFT.Constraint,
            `RIFT.Literal, `RIFT.Interval, `RIFT.Span, `RIFT.normalizeSense,
            `RIFT.Transition, `RIFT.Arc, `RIFT.countTrue, `RIFT.disjointTasks,
            `RIFT.disjointBoxes, `RIFT.resource, `RIFT.singleCycle, `RIFT.accepts]
          if !semantic.any (fun p => p.isPrefixOf dep) ||
              [`RIFT.Model.mk, `RIFT.Model.addFamily, `RIFT.Model.addConstraint,
               `RIFT.Problem.mk].contains dep then
            fail "solver_only_lean" s!"{n} uses {dep} outside the supplied auxiliary models"
      if (base.find? dep).isNone then todo := dep :: todo

def validate (kernel : Kernel.Environment) (plain : Bool) : IO (Array (Premise × Expr)) := do
  let some (.thmInfo thm) := kernel.find? `solution |
    fail "missing_theorem" "declare theorem solution : RIFT.Goal baseModel.denote"
  let some (.defnInfo model) := kernel.find? `baseModel |
    fail "missing_declaration" "expected def baseModel : RIFT.Model V"
  unless thm.levelParams.isEmpty && model.levelParams.isEmpty do
    fail "goal_mismatch" "solution and baseModel must be closed"
  let env := Environment.ofKernelEnv kernel
  let expected ← if plain then
    pure (mkApp2 (mkConst `SparseGoal) (mkConst `FixedBase.Point) (mkConst `baseModel))
  else do
    let .ok ty := Kernel.whnf env {} model.type | fail "goal_mismatch" "invalid baseModel type"
    unless ty.isAppOfArity `RIFT.Model 1 do fail "goal_mismatch" s!"expected RIFT.Model V, got {ty}"
    let v := ty.appArg!
    let problem := mkApp2 (mkConst `RIFT.Model.denote) v (mkConst `baseModel)
    pure (mkApp2 (mkConst `RIFT.Goal) (mkApp (mkConst `RIFT.Assignment) v) problem)
  let .ok _ := Kernel.check env {} expected | fail "goal_mismatch" "invalid goal application"
  let mut rest := thm.type
  let mut facts := #[]
  -- Stop at the goal before looking for any further ∀, even for unfolded goals.
  while !Kernel.isDefEqGuarded env {} expected rest do
    let .forallE _ domain body .default := rest.consumeMData |
      fail "goal_mismatch" (if plain then "expected SparseGoal baseModel" else s!"Expected RIFT.Goal baseModel.denote, got {toString rest |>.take 800}")
    if domain.hasLooseBVars || body.hasLooseBVars then
      fail "goal_mismatch" s!"premise {facts.size+1}: dependent parameters are not supported"
    facts := facts.push (← premise domain (facts.size+1))
    rest := body
  return facts

-- Lean generates equation lemmas on demand in each importing module. Unlike
-- finalizeImport, require identical proof terms too: audit and model identity
-- must not depend on which proof happened to be read first.
private def sameTheorem (a b : ConstantInfo) : Bool :=
  match a, b with
  | .thmInfo t, .thmInfo u =>
    ![`solution, `baseModel, `RIFT.Goal, `SparseGoal].contains t.name && t.name.getRoot != `RIFTGoal && t == u
  | _, _ => false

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
        if prev != n && sameTheorem constants[ci.name]! ci then continue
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
  let proofMode := req.model.isNone && req.binding.isNone
  let owner := (owners.find? `solution).getD .anonymous
  if proofMode then
    if owner.isAnonymous then fail "missing_theorem" "expected theorem solution"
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
  let mut base := trusted.env.toKernelEnv
  if proofMode then
    let goalData ← readObject (← findOLean goal) regions
    let mut goalDecls := {}
    for ci in goalData.constants do goalDecls := goalDecls.insert ci.name ci
    base ← base.replay goalDecls
  for (n, ci) in constants do
    if let some original := base.find? n then
      unless sameTheorem original ci do fail "trusted_module_override" s!"declaration {n}"
      constants := constants.erase n
  let t1 ← IO.monoMsNow
  let details := [("read_ms", toJson (t1-t)), ("dependencies", toJson req.modules),
    ("declarations", toJson constants.size)]
  let checked ← try base.replay constants catch ex =>
    return Json.mkObj <| [("error", toJson s!"kernel_rejected: {ex}"),
      ("kernel_ms", toJson ((← IO.monoMsNow)-t1))] ++ details
  let t2 ← IO.monoMsNow
  if let some term := req.model then
    let m ← IO.ofExcept term.decode
    let env := Environment.ofKernelEnv checked
    let .ok ty := Kernel.check env {} m |
      fail "model_identity" "cannot check the application; import the compiled model definition in the solve script"
    let .ok ty := Kernel.whnf env {} ty | fail "model_identity" "invalid model type"
    unless ty.isAppOfArity `RIFT.Model 1 do fail "model_identity" "expected a closed RIFT.Model"
    let native ← audit checked m.getUsedConstants.toList
    let (groups, summaries) ← identities base checked root #[m] (some (req.cachedRoots.getD #[]))
    IO.FS.writeFile (root / ".native") (toJson native).compress
    return Json.mkObj <| [("native_axioms", toJson native), ("model_groups", toJson groups),
      ("model_summaries", toJson summaries),
      ("kernel_ms", toJson (t2-t1)), ("audit_ms", toJson ((← IO.monoMsNow)-t2))] ++ details
  let some baseModule := owners.find? `baseModel | fail "missing_declaration" "expected def baseModel"
  if let some expected := req.binding then
    unless baseModule == expected.toName do fail "binding_mismatch" s!"baseModel declared in {baseModule}, expected {expected}"
  let details := ("base_module", toJson baseModule.toString) :: details
  let result ← try
    let plain := req.solverOnlyLean.getD false
    let facts ← if proofMode then validate checked plain else pure #[]
    if proofMode && plain then
      unless req.directInput.getD false && baseModule == `BaseModel do
        fail "solver_only_lean" "expected the supplied plain BaseModel"
      checkPlain base checked (facts.map Prod.snd)
    let native ← audit checked (if proofMode then [`solution, `baseModel] else [`baseModel])
    -- Direct inputs use the host object itself as the proof's reference.
    unless proofMode && req.directInput.getD false do
      saveClosure trusted.env.toKernelEnv checked #[`baseModel] (root / ".base-model")
    let (groups, summaries) ← identities trusted.env.toKernelEnv checked root (facts.map Prod.snd)
    pure [("model_groups", toJson groups), ("model_summaries", toJson summaries),
      ("native_axioms", toJson native), ("solution_module", toJson owner.toString),
      ("premises", toJson (facts.map Prod.fst))]
  catch ex =>
    pure [("error", toJson ex.toString)]
  let t3 ← IO.monoMsNow
  return Json.mkObj <| result ++ [("kernel_ms", toJson (t2-t1)),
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
