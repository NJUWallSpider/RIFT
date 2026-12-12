import RIFTProof.Model

namespace Rift.PackedModel

/-- Decode the signed integer or numerator/positive-denominator form emitted by
the protected exact-model generator. -/
def rational? (data : String) : Option ℚ :=
  match data.splitOn "/" with
  | [numerator] => do
      return mkRat (← numerator.toInt?) 1
  | [numerator, denominator] => do
      let num ← numerator.toInt?
      let den ← denominator.toNat?
      if den = 0 then none else some (mkRat num den)
  | _ => none

private def bound? (data : String) : Option (Option ℚ) :=
  if data = "-" then some none else (rational? data).map some

private def integerFlag? : String → Option Bool
  | "0" => some false
  | "1" => some true
  | _ => none

private def column? (data : String) : Option Variable :=
  match data.splitOn "," with
  | [lower, upper, integer] => do
      return ⟨← bound? lower, ← bound? upper, ← integerFlag? integer⟩
  | _ => none

private def entry? (data : String) : Option (Nat × ℚ) :=
  match data.splitOn ":" with
  | [index, coefficient] => do
      return (← index.toNat?, ← rational? coefficient)
  | _ => none

private def records (separator data : String) : List String :=
  if data.isEmpty then []
  else
    let fields := data.splitOn separator
    if data.endsWith separator then fields.dropLast else fields

/-- Empty text encodes the empty sparse row or objective. -/
def entryBlock? (data : String) : Option (List (Nat × ℚ)) :=
  (records ";" data).mapM entry?

private def row? (data : String) : Option Row :=
  match data.splitOn "," with
  | [lower, upper, entries] => do
      return ⟨← bound? lower, ← bound? upper, ← entryBlock? entries⟩
  | _ => none

def columnBlock? (data : String) : Option (List Variable) :=
  (records "\n" data).mapM column?

def rowBlock? (data : String) : Option (List Row) :=
  (records "\n" data).mapM row?

/- The list forms are used for well-formed data from the protected generator.
   Use the Option decoders when validating text that may be malformed. -/

def columnBlock (data : String) : List Variable :=
  (columnBlock? data).getD []

def rowBlock (data : String) : List Row :=
  (rowBlock? data).getD []

def entryBlock (data : String) : List (Nat × ℚ) :=
  (entryBlock? data).getD []

/-- The protected generator sets `n` to the actual number of encoded columns.
For a block of that size this gives the same ordered columns as `columnBlock`,
with a length Lean can reduce without decoding the text. -/
def fixedColumns (n : Nat) (data : String) : List Variable :=
  let columns := (columnBlock data).toArray
  List.ofFn fun i : Fin n => columns[i.val]?.getD ⟨none, none, false⟩

@[simp] theorem length_fixedColumns (n : Nat) (data : String) :
    (fixedColumns n data).length = n := by
  simp [fixedColumns]

/-- A correctly counted block is the original decoded column sequence. -/
theorem fixedColumns_eq_columnBlock (n : Nat) (data : String)
    (count : (columnBlock data).length = n) :
    fixedColumns n data = columnBlock data := by
  apply List.ext_getElem?
  intro i
  by_cases inside : i < n
  · have h : i < (columnBlock data).length := by simpa [count] using inside
    simp [fixedColumns, inside, getElem?_pos (columnBlock data) i h]
  · have h : (columnBlock data).length ≤ i := by
      simpa [count] using Nat.le_of_not_gt inside
    simp [fixedColumns, inside, List.getElem?_eq_none h]

/-- Skip a protected prefix by its declared length, preserving the original
index of the first column after it. -/
theorem getElem?_fixedColumns_append (n : Nat) (data : String)
    (column : Variable) (suffix : List Variable) :
    (fixedColumns n data ++ column :: suffix)[n]? = some column := by
  rw [List.getElem?_append_right (by simp)]
  simp

open Lean Lean.Elab.Term

private def rationalExpr (value : ℚ) : Expr :=
  mkApp2 (mkConst ``mkRat) (toExpr value.num) (mkNatLit value.den)

private def boundExpr : Option ℚ → Expr
  | none => mkApp (mkConst ``Option.none [.zero]) (mkConst ``Rat)
  | some value => mkApp2 (mkConst ``Option.some [.zero]) (mkConst ``Rat) (rationalExpr value)

private def columnExpr (column : Variable) : Expr :=
  mkApp3 (mkConst ``Variable.mk) (boundExpr column.lower) (boundExpr column.upper)
    (toExpr column.integer)

private def entryType : Expr :=
  mkApp2 (mkConst ``Prod [.zero, .zero]) (mkConst ``Nat) (mkConst ``Rat)

private def entryExpr (entry : Nat × ℚ) : Expr :=
  mkAppN (mkConst ``Prod.mk [.zero, .zero])
    #[mkConst ``Nat, mkConst ``Rat, mkNatLit entry.1, rationalExpr entry.2]

private def entriesExpr (entries : List (Nat × ℚ)) : MetaM Expr :=
  Lean.Meta.mkListLit entryType (entries.map entryExpr)

private def rowExpr (row : Row) : MetaM Expr := do
  return mkApp3 (mkConst ``Row.mk) (boundExpr row.lower) (boundExpr row.upper)
    (← entriesExpr row.entries)

/- These elaborators decode a literal in the protected target source and emit
   typed data expressions. The kernel subsequently checks the resulting term. -/

elab "packedColumns%" data:str : term => do
  let some columns := columnBlock? data.getString
    | throwErrorAt data "invalid packed column block"
  Lean.Meta.mkListLit (mkConst ``Variable) (columns.map columnExpr)

elab "packedRows%" data:str : term => do
  let some rows := rowBlock? data.getString
    | throwErrorAt data "invalid packed row block"
  Lean.Meta.mkListLit (mkConst ``Row) (← rows.mapM fun row => liftM (rowExpr row))

elab "packedEntries%" data:str : term => do
  let some entries := entryBlock? data.getString
    | throwErrorAt data "invalid packed sparse entries"
  entriesExpr entries

end Rift.PackedModel
