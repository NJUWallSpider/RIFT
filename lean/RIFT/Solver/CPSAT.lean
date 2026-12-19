module
public import RIFT.Solver.Result

@[expose] public section
namespace RIFT.CPSAT
open Lean
variable {n : Nat}

def affine (a : Affine (Fin n)) : Json :=
  .arr #[Wire.rat a.constant, Wire.termList a.canonical]

def literal (l : Literal (Fin n)) : Json := .arr #[toJson l.var.val, toJson l.positive]

def task (i : Interval (Fin n)) : Json :=
  .arr #[affine i.start, affine i.size, affine i.stop, toJson (i.presence.map literal)]

def constraint : Constraint (Fin n) → Json
  | .linear a l u => .arr #[.str "linear", affine a, Wire.lower l, Wire.upper u]
  | .boolOr ls => .arr #[.str "boolOr", .arr (ls.map literal)]
  | .boolAnd ls => .arr #[.str "boolAnd", .arr (ls.map literal)]
  | .boolXor ls => .arr #[.str "boolXor", .arr (ls.map literal)]
  | .exactlyOne ls => .arr #[.str "exactlyOne", .arr (ls.map literal)]
  | .atMostOne ls => .arr #[.str "atMostOne", .arr (ls.map literal)]
  | .allDifferent es => .arr #[.str "allDifferent", .arr (es.map affine)]
  | .element i es t => .arr #[.str "element", affine i, .arr (es.map affine), affine t]
  | .table es rows => .arr #[.str "table", .arr (es.map affine), toJson rows]
  | .enforced l c => .arr #[.str "enforced", literal l, constraint c]
  | .interval i => .arr #[.str "interval", task i]
  | .noOverlap ts => .arr #[.str "noOverlap", .arr (ts.map task)]
  | .noOverlap2D ts us => .arr #[.str "noOverlap2D", .arr (ts.map task), .arr (us.map task)]
  | .cumulative ts ds c =>
    .arr #[.str "cumulative", .arr (ts.map task), .arr (ds.map affine), affine c]
  | .circuit arcs => .arr #[.str "circuit", .arr (arcs.map fun (i,j,l) =>
      .arr #[toJson i, toJson j, literal l])]
  | .automaton es s fs ts =>
    .arr #[.str "automaton", .arr (es.map affine), toJson s, toJson fs,
      .arr (ts.map fun (i,v,j) => .arr #[toJson i, toJson v, toJson j])]

def write (out : IO.FS.Stream) (m : FlatModel n) : IO Unit := do
  let obj := { m.objective with expr := m.objective.expr.canonical }
  Wire.header out "rift-cp" m.column obj m.rows.length
  for r in m.rows do
    Wire.emit out #[.str "cp", .str r.name, constraint r.con]
  out.flush

/-- The isolated host exporter uses the same CP stream as standalone solves. -/
def exportModel {V : Type} (m : Model V) : IO Unit := do
  match flatten m with
  | .ok f => write (← IO.getStdout) f
  | .error e => throw (IO.userError (toString e))

def solve {V : Type} (m : Model V) (opts : SolveOptions := {})
    (origin : Solver.Origin m := by riftCaptureModel) : IO (Except SolveError SolveReceipt) := do
  if (← IO.getEnv "RIFT_SOLVER_SERVICE").isSome then
    return ← Solver.managed .cpSat m opts origin
  match flatten m with
  | .error e => return .error (.model e)
  | .ok f => Solver.run .cpSat opts m.index.size (write · f)

end RIFT.CPSAT
