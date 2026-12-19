module
public import Lean.Data.Json
public import RIFT.Linear

/-! Versioned, line-delimited exchange. Numbers in a model are exact, including
the objective offset. Column numbers in terms refer to the preceding column records. -/
@[expose] public section
namespace RIFT.Wire
open Lean
variable {n : Nat}

def rat (q : Rat) : Json :=
  if q.den == 1 then
    if q.num == 0 then .str "0/1" else if q.num == 1 then .str "1/1"
    else if q.num == -1 then .str "-1/1" else .str s!"{q.num}/1"
  else .str s!"{q.num}/{q.den}"

def lower : LowerBound → Json
  | .negInf => .null
  | .finite q => rat q

def upper : UpperBound → Json
  | .posInf => .null
  | .finite q => rat q

def termList (a : Affine (Fin n)) : Json :=
  .arr (a.terms.map fun (v,k) => .arr #[toJson v.val, rat k])

def emit (out : IO.FS.Stream) (record : Array Json) : IO Unit :=
  out.putStrLn (Json.arr record).compress

-- Stream the hot linear records directly. Keep Lean's JSON escaping for names
-- and preserve the exact wire bytes, including the denominator of integers.
def appendRat (s : String) (q : Rat) : String :=
  if q.den = 1 then
    if q.num = 0 then s ++ "\"0/1\"" else if q.num = 1 then s ++ "\"1/1\""
    else if q.num = -1 then s ++ "\"-1/1\"" else s.push '"' ++ toString q.num ++ "/1\""
  else s.push '"' ++ toString q.num ++ "/" ++ toString q.den ++ "\""

def appendTerms (s : String) (a : Affine (Fin n)) : String := Id.run do
  let mut line := s.push '['
  let mut first := true
  for (v, q) in a.terms do
    if !first then line := line.push ','
    first := false
    line := appendRat (line.push '[' ++ toString v.val ++ ",") q
    line := line.push ']'
  return line ++ "]]\n"

def appendColumn (line : String) (c : ColumnSpec) : String :=
  let bounds (line : String) (lo : LowerBound) (hi : UpperBound) :=
    let line := match lo with
      | .negInf => line ++ "null,"
      | .finite q => (appendRat line q).push ','
    match hi with
    | .posInf => line ++ "null]\n"
    | .finite q => appendRat line q ++ "]\n"
  let line := Json.renderString c.name (line ++ "[\"c\",")
  match c.domain with
  | .binary => line ++ ",\"int\",\"0/1\",\"1/1\"]\n"
  | .integer l u => bounds (line ++ ",\"int\",") l u
  | .real l u => bounds (line ++ ",\"real\",") l u
  | .finiteInt rs => line ++ ",\"set\"," ++ (toJson rs).compress ++ "]\n"

def columns {V : Type} (out : IO.FS.Stream) (tag : String) (col : Fin n → ColumnSpec)
    (obj : Objective V) (count : Nat) : IO Unit := do
  let sense := if obj.sense == .min then "min" else "max"
  emit out #[.str tag, toJson 1, .str sense, rat obj.expr.constant, toJson n, toJson count]
  let mut line := ""
  for h : i in [:n] do
    line := appendColumn line (col ⟨i, h.upper⟩)
    if line.utf8ByteSize ≥ 65536 then
      out.putStr line
      line := ""
  out.putStr line

def header (out : IO.FS.Stream) (tag : String) (col : Fin n → ColumnSpec)
    (obj : Objective (Fin n)) (count : Nat) : IO Unit := do
  columns out tag col obj count
  emit out #[.str "o", termList obj.expr]

def writeBody (out : IO.FS.Stream) (m : LinearModel n) : IO Unit := do
  out.putStr (appendTerms "[\"o\"," m.objective.expr)
  let mut line := ""
  for r in m.rows do
    let op := match r.relation with
      | .eq => ",\"E\","
      | .ge => ",\"G\","
      | .le => ",\"L\","
    line := Json.renderString r.name (line ++ "[\"r\",")
    line := appendTerms ((appendRat (line ++ op) r.rhs).push ',') r.expr
    if line.utf8ByteSize ≥ 65536 then
      out.putStr line
      line := ""
  out.putStr line
  out.flush

def writeLinear (out : IO.FS.Stream) (m : LinearModel n) : IO Unit := do
  columns out "rift-linear" m.column m.objective m.rows.length
  writeBody out m

-- Only a successful MIP projection can supply a body. Its linear rows are
-- independent of column domains. The host checks equality of the index,
-- objective and groups in one frozen environment before passing it back.
structure Body where
  count : Nat
  data : ByteArray

abbrev Writer := Option Body → IO (Option Body)

def writeInstance {V : Type} (m : Model V) : Writer := fun previous => do
  let out ← IO.getStdout
  if let some body := previous then
    let cols := Vector.ofFn (m.column ∘ m.index.decode)
    let col := fun i : Fin m.index.size => cols[i.val]
    let specs := List.ofFn col
    if let .error e := checkEntries "column" ColumnSpec.name columnError ∅ specs then
      throw (IO.userError (toString e))
    for c in specs do
      if let .finiteInt _ := c.domain then
        throw (IO.userError (toString (ModelError.unsupportedDomain c.name)))
    columns out "rift-linear" col m.objective body.count
    out.write body.data
    out.flush
    return previous
  let l ← IO.ofExcept (expandMIP m)
  let count := l.rows.length
  columns out "rift-linear" l.column l.objective count
  -- Bound the retained body. Larger models continue streaming normally.
  let buf ← IO.mkRef (some ByteArray.empty)
  let tee := { out with putStr := fun s => do
    out.putStr s
    buf.modify fun data => data.bind fun b =>
      if b.size + s.utf8ByteSize > 16 * 1024 * 1024 then none else some (b ++ s.toUTF8) }
  writeBody tee l
  return (← buf.get).map fun data => ⟨count, data⟩

/-- Only the fixed exporter calls this during binding. -/
def exportModel {V : Type} (m : Model V) : IO Unit := do
  match expandMIP m with
  | .ok l => writeLinear (← IO.getStdout) l
  | .error e => throw (IO.userError (toString e))

end RIFT.Wire
