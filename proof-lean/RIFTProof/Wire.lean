import Lean

namespace Rift.ProofWire

/- The elaborator can execute tactics. Pass only expression and declaration data
   to the independent kernel, which never imports a candidate-written .olean. -/
open Lean

private def schema : Nat := 2
private def maxDeclarations : Nat := 256
private def certificateName : Name := `Rift.Controller.certificate

private inductive NamePart where
  | str (value : String)
  | num (value : Nat)
  deriving ToJson, FromJson

private def nameParts : Name → List NamePart → List NamePart
  | .anonymous, suffix => suffix
  | .str base value, suffix => nameParts base (.str value :: suffix)
  | .num base value, suffix => nameParts base (.num value :: suffix)

private def encodeName (name : Name) : List NamePart := nameParts name []

private def decodeName (parts : List NamePart) : Name :=
  parts.foldl (fun parent part => match part with
    | .str value => .str parent value
    | .num value => .num parent value) .anonymous

private inductive Universe where
  | zero
  | succ (level : Universe)
  | max (left right : Universe)
  | imax (left right : Universe)
  | param (name : List NamePart)
  deriving ToJson, FromJson

private def encodeLevel (params : Std.HashSet Name) : Level → Except String Universe
  | .zero => pure .zero
  | .succ u => return .succ (← encodeLevel params u)
  | .max a b => return .max (← encodeLevel params a) (← encodeLevel params b)
  | .imax a b => return .imax (← encodeLevel params a) (← encodeLevel params b)
  | .param name =>
      if params.contains name then pure (.param (encodeName name))
      else throw "out-of-scope universe parameter"
  | .mvar _ => throw "unexpected universe metavariable"

private def decodeLevel (params : Std.HashSet Name) : Universe → Except String Level
  | .zero => pure .zero
  | .succ u => return .succ (← decodeLevel params u)
  | .max a b => return .max (← decodeLevel params a) (← decodeLevel params b)
  | .imax a b => return .imax (← decodeLevel params a) (← decodeLevel params b)
  | .param parts =>
      let name := decodeName parts
      if params.contains name then pure (.param name)
      else throw "out-of-scope universe parameter"

private inductive Term where
  | bvar (index : Nat)
  | sort (level : Universe)
  | const (name : List NamePart) (levels : List Universe)
  | app (fn arg : Term)
  | lam (type value : Term)
  | forallE (type value : Term)
  | letE (type value body : Term)
  | natLit (value : Nat)
  | strLit (value : String)
  | proj (name : List NamePart) (index : Nat) (operand : Term)
  deriving ToJson, FromJson

private def encodeTerm (params : Std.HashSet Name) : Expr → Except String Term
  | .bvar i => pure (.bvar i)
  | .sort u => return .sort (← encodeLevel params u)
  | .const name levels => return .const (encodeName name) (← levels.mapM (encodeLevel params))
  | .app fn arg => return .app (← encodeTerm params fn) (← encodeTerm params arg)
  | .lam _ type body _ => return .lam (← encodeTerm params type) (← encodeTerm params body)
  | .forallE _ type body _ =>
      return .forallE (← encodeTerm params type) (← encodeTerm params body)
  | .letE _ type value body _ =>
      return .letE (← encodeTerm params type) (← encodeTerm params value) (← encodeTerm params body)
  | .lit (.natVal value) => pure (.natLit value)
  | .lit (.strVal value) => pure (.strLit value)
  | .proj name index operand => return .proj (encodeName name) index (← encodeTerm params operand)
  | .mdata _ expr => encodeTerm params expr
  | .fvar _ | .mvar _ => throw "expected a closed proof term"

private def decodeTerm (params : Std.HashSet Name) (depth : Nat) : Term → Except String Expr
  | .bvar i =>
      if i < depth then pure (.bvar i) else throw "out-of-scope bound variable"
  | .sort u => return .sort (← decodeLevel params u)
  | .const name levels => return .const (decodeName name) (← levels.mapM (decodeLevel params))
  | .app fn arg => return .app (← decodeTerm params depth fn) (← decodeTerm params depth arg)
  | .lam type body =>
      return .lam `x (← decodeTerm params depth type) (← decodeTerm params (depth + 1) body) .default
  | .forallE type body =>
      return .forallE `x (← decodeTerm params depth type) (← decodeTerm params (depth + 1) body)
        .default
  | .letE type value body =>
      return .letE `x (← decodeTerm params depth type) (← decodeTerm params depth value)
        (← decodeTerm params (depth + 1) body) false
  | .natLit value => pure (.lit (.natVal value))
  | .strLit value => pure (.lit (.strVal value))
  | .proj name index operand =>
      return .proj (decodeName name) index (← decodeTerm params depth operand)

private inductive DeclKind where
  | «theorem» | definition
  deriving Inhabited, ToJson, FromJson

private structure WireDecl where
  name : List NamePart
  levelParams : List (List NamePart)
  type : Term
  value : Term
  kind : DeclKind
  deriving ToJson, FromJson

private structure Package where
  schema : Nat
  root : Term
  declarations : Array WireDecl
  deriving ToJson, FromJson

private structure Auxiliary where
  name : Name
  levelParams : List Name
  type : Expr
  value : Expr
  kind : DeclKind

private def checkParams (names : List Name) : Except String (Std.HashSet Name) := do
  let mut params : Std.HashSet Name := {}
  for name in names do
    if name == .anonymous || params.contains name then
      throw "invalid or duplicate universe parameter"
    params := params.insert name
  return params

private def packDecl (decl : Auxiliary) : Except String WireDecl := do
  let params ← checkParams decl.levelParams
  return ⟨encodeName decl.name, decl.levelParams.map encodeName,
    ← encodeTerm params decl.type, ← encodeTerm params decl.value, decl.kind⟩

private def unpackDecl (decl : WireDecl) : Except String Auxiliary := do
  let levels := decl.levelParams.map decodeName
  let params ← checkParams levels
  return ⟨decodeName decl.name, levels, ← decodeTerm params 0 decl.type,
    ← decodeTerm params 0 decl.value, decl.kind⟩

private def references (found : Std.HashSet Name) : Expr → Std.HashSet Name
  | .const name _ => found.insert name
  | .app fn arg => references (references found fn) arg
  | .lam _ type body _ | .forallE _ type body _ => references (references found type) body
  | .letE _ type val body _ => references (references (references found type) val) body
  | .proj name _ operand => references (found.insert name) operand
  | .mdata _ expr => references found expr
  | _ => found

private structure Closure where
  active : Std.HashSet Name := {}
  done : Std.HashSet Name := {}
  ordered : Array Auxiliary := #[]

/-- Resolve only reachable definitions, post-ordering each node after its dependencies.
    Replaying the graph uses the independent trusted environment's set of leaves. -/
private partial def visit (isTrusted : Name → Bool) (resolve : Name → Except String Auxiliary)
    (name : Name) : StateT Closure (Except String) Unit := do
  let visited ← get
  if visited.done.contains name || isTrusted name then
    return
  if visited.active.contains name then
    throw s!"cyclic proof dependency {name}"
  if visited.active.size + visited.done.size >= maxDeclarations then
    throw "proof dependency limit exceeded"
  let decl ← liftM (resolve name)
  modify fun s => {s with active := s.active.insert name}
  for dependency in references (references {} decl.type) decl.value do
    visit isTrusted resolve dependency
  modify fun s => {
    active := s.active.erase name
    done := s.done.insert name
    ordered := s.ordered.push decl
  }

private def order (isTrusted : Name → Bool) (root : Expr)
    (resolve : Name → Except String Auxiliary) : Except String (Array Auxiliary) := do
  let (_, visited) ← (do
    for name in references {} root do
      visit isTrusted resolve name
    ) |>.run {}
  return visited.ordered

private def fromEnvironment (env : Environment) (name : Name) : Except String Auxiliary :=
  match env.find? name with
  | some (.thmInfo decl) =>
      pure ⟨name, decl.levelParams, decl.type, decl.value, .«theorem»⟩
  | some (.defnInfo decl) =>
      if decl.safety == .safe then pure ⟨name, decl.levelParams, decl.type, decl.value, .definition⟩
      else throw s!"unsupported proof dependency: unsafe or partial definition {name}"
  | some (.axiomInfo _) => throw s!"proof depends on disallowed axiom {name}"
  | some (.opaqueInfo _) => throw s!"unsupported proof dependency: opaque constant {name}"
  | some (.quotInfo _) => throw s!"unsupported proof dependency: quotient declaration {name}"
  | some (.inductInfo _) => throw s!"unsupported proof dependency: inductive type {name}"
  | some (.ctorInfo _) => throw s!"unsupported proof dependency: constructor {name}"
  | some (.recInfo _) => throw s!"unsupported proof dependency: recursor {name}"
  | none => throw s!"missing proof dependency {name}"

def encode (value : Expr) : Except String String := do
  return (toJson (← encodeTerm {} value)).compress

/-- The trusted leaves of a candidate package are precisely the constants
    imported by the independent verifier. -/
def importTarget : IO Environment :=
  importModules (loadExts := false) #[{ module := `RIFTTarget }] {}

private partial def moduleClosure (direct : Std.HashMap Name (Array Import))
    (seen : Std.HashSet Name) (name : Name) : Except String (Std.HashSet Name) := do
  if seen.contains name then return seen
  let some imports := direct.get? name | throw s!"missing protected import {name}"
  let mut seen := seen.insert name
  for imported in imports do
    seen ← moduleClosure direct seen imported.module
  return seen

/-- The elaborator is also a non-module Lean file, so the protected target's
    transitive imports are loaded at the same private level as independent replay.
    Index that subset in the pre-elaboration environment to avoid loading it again. -/
private def trustedLeaves (snapshot : Environment) : Except String (Name → Bool) := do
  let modules := snapshot.header.moduleNames
  let mut direct : Std.HashMap Name (Array Import) := {}
  for index in [:modules.size] do
    let some data := snapshot.header.moduleData[index]? |
      throw "missing protected import metadata"
    direct := direct.insert modules[index]! data.imports
  let trusted ← moduleClosure direct {} `RIFTTarget
  return fun name =>
    match snapshot.getModuleIdxFor? name >>= fun idx => modules[idx]? with
    | some imported => trusted.contains imported && snapshot.contains name
    | none => false

def encodePackage (snapshot elaborated : Environment) (root : Expr) : Except String String := do
  let isTrusted ← trustedLeaves snapshot
  let declarations ← order isTrusted root (fromEnvironment elaborated)
  let data : Package := ⟨schema, ← encodeTerm {} root, ← declarations.mapM packDecl⟩
  return (toJson data).compress

private def Auxiliary.toDeclaration (decl : Auxiliary) : Declaration :=
  match decl.kind with
  | .«theorem» => .thmDecl {
      name := decl.name
      levelParams := decl.levelParams
      type := decl.type
      value := decl.value
    }
  | .definition => .defnDecl {
      name := decl.name
      levelParams := decl.levelParams
      type := decl.type
      value := decl.value
      hints := .regular 0
      safety := .safe
    }

/-- Re-derive the complete closure from the Controller's size- and shape-checked
    snapshot. Only the Controller selects the root's declared type. -/
def replay (trusted : Environment) (target : Name) (source : String) : Except String Environment := do
  let data : Package ← fromJson? (← Json.parse source)
  if data.schema != schema then
    throw "unsupported proof package schema"
  if data.declarations.size > maxDeclarations then
    throw "proof dependency limit exceeded"
  let root ← decodeTerm {} 0 data.root
  let mut offered : Std.HashMap Name Auxiliary := {}
  for packed in data.declarations do
    let name := decodeName packed.name
    if name == .anonymous || name == certificateName || trusted.contains name then
      throw s!"invalid proof dependency name {name}"
    if offered.contains name then
      throw s!"duplicate proof dependency {name}"
    offered := offered.insert name (← unpackDecl packed)
  let declarations ← order trusted.contains root fun name =>
    match offered.get? name with
    | some declaration => pure declaration
    | none => throw s!"missing proof dependency {name}"
  if declarations.size != offered.size then
    throw "proof package contains declarations outside the dependency closure"
  let mut checked := trusted
  for dep in declarations do
    match checked.addDeclCore 2000000000 dep.toDeclaration none (doCheck := true) with
    | .ok next => checked := next
    | .error _ => throw s!"proof dependency {dep.name} does not kernel-check"
  let certificate := Declaration.thmDecl
    { name := certificateName, type := mkConst target, levelParams := [], value := root }
  match checked.addDeclCore 2000000000 certificate none (doCheck := true) with
  | .ok verified => return verified
  | .error _ => throw "proof term does not kernel-check against the protected target"

end Rift.ProofWire
