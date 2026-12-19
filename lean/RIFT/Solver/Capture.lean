module
public import Lean.ToExpr
public import Lean.Data.Json
public meta import Lean

/-! Capture just the typed application at an ordinary solve call. The host
checks this untrusted description and the frozen modules before evaluation. -/
@[expose] public section
namespace RIFT.Solver
open Lean

inductive Term where
  | const (name : String) (levels : List Nat)
  | app (fn arg : Term)
  | nat (value : Nat)
  | str (value : String)
  | sort (level : Nat)
  | unsupported (reason : String)
  deriving Inhabited, ToJson, FromJson

def levelAt (n : Nat) : Level := Nat.repeat Level.succ n .zero

partial def Term.decode : Term → Except String Expr
  | .const n us => do
    if n.isEmpty || n.toName.toString != n || us.any (· > 64) then throw "invalid model constant"
    return mkConst n.toName (us.map levelAt)
  | .app f a => return mkApp (← f.decode) (← a.decode)
  | .nat n => return mkRawNatLit n
  | .str s => return mkStrLit s
  | .sort u => if u ≤ 64 then .ok (mkSort (levelAt u)) else .error "invalid sort"
  | .unsupported msg => .error msg

partial def Term.encode (e : Expr) : Term :=
  match e.consumeMData with
  | .const n us => .const n.toString (us.map (fun l => l.toNat.getD 65))
  | .app f a => .app (encode f) (encode a)
  | .lit (.natVal n) => .nat n
  | .lit (.strVal s) => .str s
  | .sort u => .sort (u.toNat.getD 65)
  | _ => .unsupported "use a named model constructor with concrete arguments"

def argument {α : Type} [ToExpr α] (v : α) : Term := Term.encode (toExpr v)

structure Origin {α : Type 1} (_model : α) where
  term : Term
  modules : List String

open Meta Elab Tactic

private meta partial def captureTerm (e : Expr) : MetaM Expr := do
  let e := e.consumeMData
  if e.isFVar then
    if let some value := (← e.fvarId!.getDecl).value? then return ← captureTerm value
    return ← mkAppM ``argument #[e]
  match e with
  | .app f a => return mkApp2 (mkConst ``Term.app) (← captureTerm f) (← captureTerm a)
  | .const n us => return mkApp2 (mkConst ``Term.const) (toExpr n.toString) (toExpr (us.map (fun l => l.toNat.getD 65)))
  | .lit (.natVal n) => return mkApp (mkConst ``Term.nat) (toExpr n)
  | .lit (.strVal s) => return mkApp (mkConst ``Term.str) (toExpr s)
  | .sort u => return mkApp (mkConst ``Term.sort) (toExpr (u.toNat.getD 65))
  | _ => return ← mkAppM ``argument #[e]

-- An autoParam keeps both existing APIs and the usual optional options argument.
elab "riftCaptureModel" : tactic => do
  let target ← instantiateMVars (← getMainTarget)
  let #[ty, m] := target.getAppArgs | throwError "expected a model origin"
  let term ← try captureTerm m catch _ =>
    pure <| mkApp (mkConst ``Term.unsupported) (toExpr "pass a named model or constructor to solve, not a runtime Model parameter")
  let env ← getEnv
  let mods := env.header.moduleNames.filterMap fun n =>
    if [`RIFT, `Lean, `Std, `Mathlib, `Init, `Lake, `Batteries, `Aesop, `Qq].contains n.getRoot then none
    else some n.toString
  closeMainGoalUsing `riftCaptureModel fun _ _ =>
    pure <| mkApp4 (mkConst ``Origin.mk) ty m term (toExpr mods.toList)

end RIFT.Solver
