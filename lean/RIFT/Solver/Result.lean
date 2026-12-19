module

public import RIFT.Wire
public import RIFT.Solver.Capture
import Lean.Util.Path

/-! Explicit IO only. Receipts describe runs, and cannot create Lean proofs. -/
@[expose] public section
namespace RIFT
open Lean

inductive SolveStatus
  | optimalReported | feasibleReported | infeasibleReported | unboundedReported
  | infeasibleOrUnbounded | timeLimit | resourceLimit | interrupted | invalid | unknown | error
  deriving Repr, BEq, FromJson

inductive SolverName
  | highs | cpSat
  deriving Repr, BEq, FromJson, ToJson

structure SolveOptions where
  timeLimitMs : Nat := 10000
  threads : Nat := 1
  seed : Nat := 0
  relativeGap : Option Rat := none
  absoluteGap : Option Rat := none
  deriving Repr

structure RawSolveResult where
  status : SolveStatus
  incumbent : Option (Array Rat)
  objective : Option Rat
  bestBound : Option Rat
  wallTimeMs : Nat
  nativeStatus : String
  deriving Repr

structure SolveReceipt where
  requestId : String
  modelHash : String
  backendModelHash : String
  solver : SolverName
  solverVersion : String
  adapterHash : String
  options : SolveOptions
  raw : RawSolveResult
  evidenceId : String
  deriving Repr

def RawSolveResult.value? {V : Type} (r : RawSolveResult) (m : Model V) (v : V) : Option Rat :=
  r.incumbent.bind fun xs => xs[(m.index.encode v).val]?

inductive SolveError
  | model (reason : ModelError)
  | options (detail : String)
  | adapter (detail : String)
  | protocol (detail : String)
  deriving Repr

instance : ToString SolveError := ⟨fun e => reprStr e⟩

namespace Solver

def optionsJson (o : SolveOptions) : Json :=
  Json.mkObj [("timeLimitMs", toJson o.timeLimitMs), ("threads", toJson o.threads),
    ("seed", toJson o.seed), ("relativeGap", toJson (o.relativeGap.map Wire.rat)),
    ("absoluteGap", toJson (o.absoluteGap.map Wire.rat))]

def decodeRat (s : String) : Except String Rat := do
  let [a,b] := s.splitOn "/" | throw "expected rational n/d"
  let some n := a.toInt? | throw "invalid numerator"
  let some d := b.toNat? | throw "invalid denominator"
  if d = 0 then throw "zero denominator"
  return Rat.divInt n d

def decode (solver : SolverName) (o : SolveOptions) (size : Nat) (data : String) :
    Except String SolveReceipt := do
  let j ← Json.parse data
  let ver ← j.getObjValAs? Nat "version"
  if ver != 1 then throw "unknown receipt version"
  let actual ← j.getObjValAs? SolverName "solver"
  if actual != solver then throw "backend mismatch"
  let raw ← j.getObjVal? "raw"
  let values ← raw.getObjValAs? (Option (Array String)) "incumbent"
  if let some xs := values then
    if xs.size != size then throw "assignment length does not match the model"
  let result : RawSolveResult := {
    status := ← raw.getObjValAs? SolveStatus "status"
    incumbent := ← values.mapM (fun xs => xs.mapM decodeRat)
    objective := ← (← raw.getObjValAs? (Option String) "objective").mapM decodeRat
    bestBound := ← (← raw.getObjValAs? (Option String) "bestBound").mapM decodeRat
    wallTimeMs := ← raw.getObjValAs? Nat "wallTimeMs"
    nativeStatus := ← raw.getObjValAs? String "nativeStatus"
  }
  return {
    solver, options := o, raw := result
    requestId := ← j.getObjValAs? String "requestId"
    modelHash := ← j.getObjValAs? String "modelHash"
    backendModelHash := ← j.getObjValAs? String "backendModelHash"
    solverVersion := ← j.getObjValAs? String "solverVersion"
    adapterHash := ← j.getObjValAs? String "adapterHash"
    evidenceId := ← j.getObjValAs? String "evidenceId"
  }

def run (solver : SolverName) (o : SolveOptions) (size : Nat)
    (write : IO.FS.Stream → IO Unit) : IO (Except SolveError SolveReceipt) := do
  if o.threads = 0 || o.timeLimitMs = 0 || o.seed > 2147483647 ||
      [o.relativeGap, o.absoluteGap].any (fun q => q.getD 0 < 0) then
    return .error (.options "require positive time/threads, nonnegative gaps and a 31-bit seed")
  try
    let python := (← IO.getEnv "RIFT_PYTHON").getD "python3"
    let adapter ← match ← IO.getEnv "RIFT_SOLVER_ADAPTER" with
      | some path => pure path
      | none => do
        let modulePath ← Lean.findOLean `RIFT.Wire
        let some root := modulePath.parent.bind (·.parent) | throw (IO.userError "missing library")
        let localAdapter := root / "solver.py"
        if ← localAdapter.pathExists then pure localAdapter.toString
        else pure (root / "../../../.." / "solver.py").toString
    let backend := if solver == .highs then "highs" else "cpSat"
    IO.FS.withTempFile fun file path => do
      write (.ofHandle file)
      file.flush
      let result ← IO.Process.output {
        cmd := python
        args := #["-I", adapter, backend, (optionsJson o).compress, path.toString]
      }
      if result.exitCode != 0 then return .error (.adapter result.stderr.trimAscii.toString)
      return (decode solver o size result.stdout).mapError SolveError.protocol
  catch e =>
    return .error (.adapter e.toString)

/-- Managed solves send the application and its modules, never a client expansion. -/
def managed {V : Type} (solver : SolverName) (m : Model V) (opts : SolveOptions)
    (origin : Origin m) : IO (Except SolveError SolveReceipt) :=
  run solver opts m.index.size fun out =>
    out.putStrLn (Json.mkObj [("model", toJson origin.term), ("modules", toJson origin.modules)]).compress

end Solver
end RIFT
