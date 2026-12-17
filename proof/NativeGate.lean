import Lean
import RiftMPS

open Lean Elab Command

/- Only ordinary definitions over Std and RiftMPS can enter the native premise.
   Never import an agent module or copy its commands into the challenge. -/
private partial def checkSyntax (s : Syntax) : CommandElabM Unit := do
  if s.isAtom && ["by", "unsafe", "partial", "sorry", "admit", "decreasing_by",
      "where", "run_tac", "aux_def", "implemented_by", "extern", "@["].contains s.getAtomVal then
    throwError "unsupported syntax in a native definition: {s.getAtomVal}"
  if s.isIdent && ["sorryAx", "Lean.ofReduceBool", "Lean.ofReduceNat",
      "lcProof", "lcUnreachable"].contains s.getId.toString then
    throwError "forbidden constant in a native definition"
  for a in s.getArgs do checkSyntax a

elab "rift_native_definitions" : command => do
  let input := Parser.mkInputContext (← IO.FS.readFile "Native.lean") "Native.lean"
  let mut state := ({} : Parser.ModuleParserState)
  repeat
    let (s, next, messages) := Parser.parseCommand input
      {env := ← getEnv, options := ← getOptions} state {}
    if messages.hasErrors then throwError "could not parse Native.lean"
    if s.isOfKind ``Parser.Command.eoi then break
    unless s.isOfKind ``Parser.Command.declaration &&
        (s[0].getArgs.all Syntax.isNone) && s[1].isOfKind ``Parser.Command.definition do
      throwError "Native.lean accepts plain def declarations only"
    checkSyntax s
    elabCommand s
    state := next
  let n := `Computations.check
  let some (.defnInfo d) := (← getEnv).find? n
    | throwError "expected def check (text : String) : Bool"
  unless d.type == Expr.forallE .anonymous (mkConst ``String) (mkConst ``Bool) .default do
    throwError "check must have type String → Bool"
  for ax in ← collectAxioms n do
    unless [``propext, ``Quot.sound, ``Classical.choice].contains ax do
      throwError "forbidden native dependency: {ax}"
