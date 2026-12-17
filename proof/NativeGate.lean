module
public import RiftMPS
public meta import Lean
public meta import Lean.Replay
public meta import Lean.Compiler.Options
public meta import Lean.Meta.Constructions.CtorIdx

public meta section
open Lean Elab Command

-- The host imports math libraries for proofs only. The compiler checks every
-- executable dependency (including generated helpers) against these phases.
private def runtimeModule (m : Name) : Bool :=
  [`Init, `Std, `RiftMPS].contains m.getRoot

private def checkCommand (s : Syntax) : CommandElabM Unit := do
  unless [``Parser.Command.declaration, `lemma, ``Parser.Command.mutual,
      ``Parser.Command.namespace, ``Parser.Command.section, ``Parser.Command.end,
      ``Parser.Command.open, ``Parser.Command.variable, ``Parser.Command.universe,
      ``Parser.Command.set_option, ``Parser.Command.in, ``Parser.Command.check,
      ``Parser.Command.print, ``Parser.Command.printSig, ``Parser.Command.printAxioms,
      ``Parser.Command.printEqns].contains s.getKind do
    throwError "unsupported Native.lean command: {s.getKind}"
  if s.isOfKind ``Parser.Command.declaration then
    unless [``Parser.Command.definition, ``Parser.Command.abbrev, ``Parser.Command.structure,
        ``Parser.Command.inductive, ``Parser.Command.theorem, ``Parser.Command.instance].contains s[1].getKind do
      throwError "unsupported Native.lean declaration: {s[1].getKind}"

-- No tactic name allowlist. Reject capabilities that execute user code, import
-- files, override the compiler or admit extra axioms, also under nested syntax.
private partial def restrict (s : Syntax) : CommandElabM Syntax := do
  if s.isOfKind ``Parser.Command.mutual then
    for d in s[1].getArgs do
      unless d.isOfKind ``Parser.Command.declaration || d.isOfKind `lemma do
        throwError "only declarations are allowed in mutual blocks"
      checkCommand d
  if s.isOfKind ``Parser.Command.in then
    unless s[0].isOfKind ``Parser.Command.set_option || s[0].isOfKind ``Parser.Command.open do
      throwError "only open and set_option may prefix a native declaration"
    checkCommand s[2]
  if s.isOfKind ``Parser.Command.declId || s.isOfKind ``Parser.Command.namespace then
    let id := if s.isOfKind ``Parser.Command.namespace then s[1] else s[0]
    if id.getId.getRoot == `_root_ then throwError "stay inside Computations"
    if (Compiler.isUnsafeRecName? id.getId).isSome then throwError "reserved compiler name"
  if s[0].isAtom && s[0].getAtomVal == "set_option" then
    unless [`maxHeartbeats, `maxRecDepth, `synthInstance.maxHeartbeats, `synthInstance.maxSize].contains s[1].getId
        && s[3].isNatLit?.any (· > 0) do
      throwError "only positive resource limits are allowed in Native.lean"
  if s.isOfKind ``Parser.Term.attributes then
    match (⟨s⟩ : TSyntax ``Parser.Term.attributes) with
    | `(Parser.Term.attributes| @[inline]) | `(Parser.Term.attributes| @[noinline])
    | `(Parser.Term.attributes| @[local simp]) | `(Parser.Term.attributes| @[scoped simp]) => return s
    -- Registrations only become visible to an importer that opens the namespace.
    | `(Parser.Term.attributes| @[simp]) => return (← `(Parser.Term.attributes| @[scoped simp])).raw
    | _ => throwError "only @[inline], @[noinline] and @[simp] are supported in Native.lean"
  if s.isOfKind ``Parser.Command.derivingClass then
    unless s[0].isNone && s[1].isIdent &&
        [`DecidableEq, `Repr, `BEq, `Hashable, `Inhabited, `Ord].contains s[1].getId do
      throwError "unsupported native deriving class"
  if s.isOfKind ``Parser.Command.computedFields then
    throwError "computed fields are not supported in Native.lean"
  if s.isOfKind ``Parser.Tactic.configItem || s.isOfKind ``Parser.Term.configItem then
    -- Boolean flags are literals. Arbitrary config expressions can be VM-evaluated.
    unless ["+", "-"].contains s[0][0].getAtomVal && s[0][1].getId != `native do
      throwError "unsupported Native.lean tactic configuration"
  if s[0].isAtom && s[0].getAtomVal == "(" && s[1].isAtom &&
      ["config", "simp_config"].contains s[1].getAtomVal then
    throwError "unsupported Native.lean tactic configuration"
  if s.isAtom && s.getAtomVal == "partial_fixpoint" then
    throwError "Native.lean requires terminating recursion, partial_fixpoint allows divergence"
  if s.isAtom && ["unsafe", "partial", "meta", "aux_def", "implemented_by", "extern", "include_str",
      "by_elab", "by_elabq", "run_tac", "run_tacq", "run_conv", "run_elab", "run_meta",
      "eval%", "trace", "success_if_fail_with_msg", "from_lrat", "plausible",
      "sorry", "admit", "native_decide", "bv_decide", "bv_decide?", "bv_check", "bv_normalize"].contains
      s.getAtomVal then
    throwError "unsupported Native.lean tactic or syntax: {s.getAtomVal}"
  if let .node info k args := s then
    let s := Syntax.node info k (← args.mapM restrict)
    if k == ``Parser.Command.instance && s[0][0].isNone then
      return s.setArg 0 (← `(Parser.Term.attrKind| scoped)).raw
    return s
  return s

private def audit (before : Environment) : CommandElabM Unit := do
  let env := (← getEnv).setExporting false
  unless env.header.isModule && Compiler.compiler.checkMeta.get (← getOptions) do
    throwError "NativeGate requires module phase checking"
  let n := `Computations.check
  let some (.defnInfo d) := env.find? n
    | throwError "expected def check (text : String) : Bool"
  unless d.type == Expr.forallE .anonymous (mkConst ``String) (mkConst ``Bool) .default do
    throwError "check must have type String → Bool"
  unless d.safety == .safe && !isNoncomputable env n && !isExtern env n &&
      (Compiler.getImplementedBy? env n).isNone && getIRPhases env n == .runtime do
    throwError "check must be an ordinary executable definition"
  for m in env.header.modules do
    unless m.irPhases == .comptime || runtimeModule m.module do
      throwError "unsupported native runtime module: {m.module}"
  let decls := env.constants.map₂.toList
  for (name, ci) in decls do
    -- Lean generates a partial runtime helper for total recursion, and an
    -- optimized constructor tag reader for inductive types. No user replacements.
    let recImpl := (Compiler.isUnsafeRecName? name).any fun parent =>
      (env.find? parent).any fun d => d.isDefinition && !d.isUnsafe && !d.isPartial
    let tagImpl := name == name.getPrefix.str "_impl" && (isCtorIdxCore? env name.getPrefix).isSome
    if (ci matches .axiomInfo _) || isExtern env name || ci.isPartial != recImpl ||
        ci.isUnsafe != tagImpl then
      throwError "unexpected native declaration: {name}"
    if let some impl := Compiler.getImplementedBy? env name then
      unless (isCtorIdxCore? env name).isSome && impl == name.str "_impl" do
        throwError "unexpected native implementation: {name}"
    for ref in ci.getUsedConstantsAsSet do
      if [``sorryAx, `Lean.ofReduceBool, `Lean.ofReduceNat, ``lcProof, ``lcUnreachable].contains ref then
        throwError "forbidden native constant: {ref}"
    for ax in ← collectAxioms name do
      unless [``propext, ``Quot.sound, ``Classical.choice].contains ax do
        throwError "forbidden native dependency: {name} uses {ax}"
  discard <| before.toKernelEnv.replay (.ofList decls)

elab "rift_native_definitions" : command => do
  let before ← getEnv
  let input := Parser.mkInputContext (← IO.FS.readFile "Native.lean") "Native.lean"
  let (header, initial, errors) ← Parser.parseHeader input
  if errors.hasErrors || HeaderSyntax.isModule header || !header.raw[1].isNone then
    throwError "invalid Native.lean header"
  for i in HeaderSyntax.imports header false do
    unless !i.isMeta && !i.importAll && (runtimeModule i.module || i.module.getRoot == `Mathlib) &&
        before.header.moduleNames.contains i.module do
      throwError "unsupported native import: {i.module}"
  let mut state := initial
  let depth := (← getScopes).length
  repeat
    let (s, next, messages) := Parser.parseCommand input
      {env := ← getEnv, options := ← getOptions} state {}
    if messages.hasErrors then throwError "could not parse Native.lean"
    if s.isOfKind ``Parser.Command.eoi then break
    withReader ({ · with fileName := input.fileName, fileMap := input.fileMap }) do
      checkCommand s
      elabCommand (← restrict s)
    unless (`Computations).isPrefixOf (← getCurrNamespace) && (← getScopes).length >= depth do
      throwError "cannot leave namespace Computations"
    state := next
  unless (← getScopes).length == depth do throwError "unclosed section or namespace in Native.lean"
  audit before
