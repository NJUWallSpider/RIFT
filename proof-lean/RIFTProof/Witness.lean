import RIFTProof.Model

namespace Rift

/-- A sparse witness lookup tree keyed by the original frozen column indices.
    Coordinates outside its support have value zero. -/
inductive SparsePointTree where
  | empty
  | branch (index : Nat) (value : ℚ) (left right : SparsePointTree)

namespace SparsePointTree

def lookup (i : Nat) : SparsePointTree → ℚ
  | .empty => 0
  | .branch index value left right =>
    if i < index then lookup i left
    else if index < i then lookup i right
    else value

def ordered (lower upper : Nat) : SparsePointTree → Bool
  | .empty => true
  | .branch index value left right =>
    decide (lower ≤ index) && decide (index < upper) && decide (value ≠ 0) &&
    ordered lower index left && ordered (index + 1) upper right

def supportMask : SparsePointTree → Nat
  | .empty => 0
  | .branch index _ left right =>
    (1 <<< index) ||| left.supportMask ||| right.supportMask

end SparsePointTree

structure PrimalWitness where
  size : Nat
  chunks : Array (Array ℚ)
  sparse : Option (Nat × SparsePointTree) := none

namespace PrimalWitness

def chunkSize : Nat := 128

def get (w : PrimalWitness) (i : Nat) : ℚ :=
  match w.sparse with
  | none => (w.chunks[i / chunkSize]?.getD #[])[i % chunkSize]?.getD 0
  | some (mask, tree) => if mask.testBit i then tree.lookup i else 0

def assignment (w : PrimalWitness) : Assignment := fun i => w.get i

def shapeOK (w : PrimalWitness) (dimension : Nat) : Bool :=
  (w.size == dimension) &&
  match w.sparse with
  | none =>
    (w.chunks.size == (w.size + chunkSize - 1) / chunkSize) &&
    w.chunks.toList.zipIdx.all (fun (chunk, i) =>
      chunk.size == min chunkSize (w.size - i * chunkSize))
  | some (mask, tree) =>
    w.chunks.isEmpty && tree.ordered 0 w.size && (mask == tree.supportMask)

def boundsOK (lower upper : Option ℚ) (q : ℚ) : Bool :=
  (match lower with | none => true | some l => decide (l ≤ q)) &&
  (match upper with | none => true | some u => decide (q ≤ u))

def columnOK (column : Variable) (q : ℚ) : Bool :=
  boundsOK column.lower column.upper q && (!column.integer || q.den == 1)

def checkColumnsFrom (w : PrimalWitness) (start : Nat) : List Variable → Bool
  | [] => true
  | column :: rest => columnOK column (w.get start) && checkColumnsFrom w (start + 1) rest

private def addTerm (w : PrimalWitness) (total : ℚ) (entry : Nat × ℚ) : ℚ :=
  match w.sparse with
  | some (mask, tree) =>
    if mask.testBit entry.1 then total + entry.2 * tree.lookup entry.1 else total
  | none =>
    let q := w.get entry.1
    if q = 0 then total else total + entry.2 * q

private theorem addTerm_spec (w : PrimalWitness) (total : ℚ) (entry : Nat × ℚ) :
    addTerm w total entry = total + entry.2 * w.get entry.1 := by
  cases sparse : w.sparse with
  | none =>
    by_cases zero : w.get entry.1 = 0 <;> simp [addTerm, sparse, zero]
  | some data =>
    obtain ⟨mask, tree⟩ := data
    by_cases present : mask.testBit entry.1 = true <;>
      simp [addTerm, get, sparse, present]

/-- Evaluate the complete row in source order. Zero coordinates require a
    lookup but no rational multiplication or addition. -/
def activity (w : PrimalWitness) (entries : List (Nat × ℚ)) : ℚ :=
  entries.foldl (addTerm w) 0

def entriesOK (w : PrimalWitness) (entries : List (Nat × ℚ)) : Bool :=
  entries.all fun (i, _) => decide (i < w.size)

def rowOK (w : PrimalWitness) (row : Row) : Bool :=
  entriesOK w row.entries && boundsOK row.lower row.upper (w.activity row.entries)

def objective (m : Mip) (w : PrimalWitness) : ℚ :=
  match m.sense with
  | .minimize => w.activity m.objective + m.offset
  | .maximize => -(w.activity m.objective + m.offset)

def objectiveOK (m : Mip) (w : PrimalWitness) (claimed : ℚ) : Bool :=
  entriesOK w m.objective && decide (objective m w = claimed)

def check (m : Mip) (w : PrimalWitness) (claimed : ℚ) : Bool :=
  shapeOK w m.columns.length &&
  checkColumnsFrom w 0 m.columns &&
  m.rows.all (rowOK w) &&
  objectiveOK m w claimed

def disproves (m : Mip) (w : PrimalWitness) (claimed bound : ℚ) : Bool :=
  check m w claimed && decide (claimed < bound)

theorem boundsOK_sound {lower upper : Option ℚ} {q : ℚ}
    (h : boundsOK lower upper q = true) : InBounds lower upper (q : ℝ) := by
  cases lower <;> cases upper <;> simp [boundsOK, InBounds] at h ⊢ <;> exact h

theorem columnOK_sound {column : Variable} {q : ℚ} (h : columnOK column q = true) :
    InBounds column.lower column.upper (q : ℝ) ∧
      (column.integer = true → ∃ z : ℤ, (q : ℝ) = (z : ℝ)) := by
  rcases Bool.and_eq_true_iff.mp h with ⟨bounds, integer⟩
  refine ⟨boundsOK_sound bounds, ?_⟩
  intro hInteger
  have den : q.den = 1 := by simpa [hInteger] using integer
  refine ⟨q.num, ?_⟩
  exact_mod_cast (Rat.coe_int_num_of_den_eq_one den).symm

theorem columns_sound {w : PrimalWitness} {start : Nat} {columns : List Variable}
    (h : checkColumnsFrom w start columns = true) :
    ∀ i column, columns[i]? = some column →
      InBounds column.lower column.upper (w.assignment (start + i)) ∧
      (column.integer = true → ∃ z : ℤ, w.assignment (start + i) = (z : ℝ)) := by
  induction columns generalizing start with
  | nil => simp
  | cons first rest ih =>
    intro i column atIndex
    rcases Bool.and_eq_true_iff.mp h with ⟨atFirst, atRest⟩
    cases i with
    | zero =>
      have equal : first = column := by simpa using atIndex
      subst column
      simpa [assignment] using columnOK_sound atFirst
    | succ i =>
      have inRest : rest[i]? = some column := by simpa using atIndex
      have result := ih atRest i column inRest
      rw [show start + (i + 1) = start + 1 + i by omega]
      exact result

theorem checkColumnsFrom_append (w : PrimalWitness) (start : Nat) (left right : List Variable) :
    checkColumnsFrom w start (left ++ right) =
      (checkColumnsFrom w start left &&
        checkColumnsFrom w (start + left.length) right) := by
  induction left generalizing start with
  | nil => simp [checkColumnsFrom]
  | cons first rest ih =>
    simp only [List.cons_append, checkColumnsFrom, List.length_cons, ih, Bool.and_assoc]
    rw [show start + 1 + rest.length = start + (rest.length + 1) by omega]

/-- Check contiguous blocks in original column order. The start of each block
    is derived from the lengths of all preceding blocks. -/
def checkColumnsBlocks (w : PrimalWitness) (start : Nat) : List (List Variable) → Bool
  | [] => true
  | block :: rest =>
    checkColumnsFrom w start block && checkColumnsBlocks w (start + block.length) rest

theorem checkColumnsBlocks_flatten (w : PrimalWitness) (start : Nat)
    (blocks : List (List Variable)) :
    checkColumnsFrom w start blocks.flatten = checkColumnsBlocks w start blocks := by
  induction blocks generalizing start with
  | nil => rfl
  | cons block rest ih =>
    simp only [List.flatten_cons, checkColumnsFrom_append, checkColumnsBlocks, ih]

theorem checkColumnsBlocks_step (w : PrimalWitness) (start next : Nat)
    (block : List Variable) {rest : List (List Variable)}
    (length : start + block.length = next)
    (head : checkColumnsFrom w start block = true)
    (tail : checkColumnsBlocks w next rest = true) :
    checkColumnsBlocks w start (block :: rest) = true := by
  simpa only [checkColumnsBlocks, length, Bool.and_eq_true_iff] using And.intro head tail

theorem flatten_length (blocks : List (List α)) :
    blocks.flatten.length = (blocks.map List.length).sum := by
  induction blocks with
  | nil => rfl
  | cons block rest ih =>
    simp only [List.flatten_cons, List.length_append, List.map_cons, List.sum_cons, ih]

def checkRowsBlocks (w : PrimalWitness) (blocks : List (List Row)) : Bool :=
  blocks.all fun block => block.all (rowOK w)

theorem checkRowsBlocks_flatten (w : PrimalWitness) (blocks : List (List Row)) :
    blocks.flatten.all (rowOK w) = checkRowsBlocks w blocks := by
  induction blocks with
  | nil => rfl
  | cons block rest ih =>
    simp only [List.flatten_cons, List.all_append]
    change (block.all (rowOK w) && rest.flatten.all (rowOK w)) =
      (block.all (rowOK w) && checkRowsBlocks w rest)
    rw [ih]

theorem checkRowsBlocks_step (w : PrimalWitness) (block : List Row) {rest : List (List Row)}
    (head : block.all (rowOK w) = true) (tail : checkRowsBlocks w rest = true) :
    checkRowsBlocks w (block :: rest) = true :=
  Bool.and_eq_true_iff.mpr ⟨head, tail⟩

private theorem foldl_activity (w : PrimalWitness) (entries : List (Nat × ℚ)) (initial : ℚ) :
    entries.foldl (addTerm w) initial =
      initial + (entries.map fun (i, coeff) => coeff * w.get i).sum := by
  induction entries generalizing initial with
  | nil => simp
  | cons entry rest ih =>
    simp only [List.foldl_cons, ih, List.map_cons, List.sum_cons, addTerm_spec, add_assoc]

theorem activity_spec (w : PrimalWitness) (entries : List (Nat × ℚ)) :
    w.activity entries = (entries.map fun (i, coeff) => coeff * w.get i).sum := by
  simp [activity, foldl_activity]

theorem activity_correct (w : PrimalWitness) (entries : List (Nat × ℚ)) :
    (w.activity entries : ℝ) = Activity entries w.assignment := by
  induction entries with
  | nil => simp [activity_spec, Activity]
  | cons entry rest ih =>
    simp only [activity_spec, Activity, List.map_cons, List.sum_cons, Rat.cast_add, Rat.cast_mul]
    simp only [activity_spec, Activity] at ih
    rw [← ih]
    rfl

private theorem sum_append (left right : List ℚ) :
    (left ++ right).sum = left.sum + right.sum := by
  induction left with
  | nil => simp
  | cons head tail ih => simp [ih, add_assoc]

theorem activity_flatten (w : PrimalWitness) (blocks : List (List (Nat × ℚ))) :
    w.activity blocks.flatten = (blocks.map (w.activity)).sum := by
  induction blocks with
  | nil => rfl
  | cons block rest ih =>
    simp only [activity_spec] at ih
    simp only [List.flatten_cons, activity_spec, List.map_append, sum_append,
      List.map_cons, List.sum_cons]
    rw [ih]

def checkRowEntryBlocks (w : PrimalWitness) (lower upper : Option ℚ)
    (blocks : List (List (Nat × ℚ))) : Bool :=
  blocks.all (entriesOK w) && boundsOK lower upper (blocks.map w.activity).sum

theorem checkRowEntryBlocks_flatten (w : PrimalWitness) (lower upper : Option ℚ)
    (blocks : List (List (Nat × ℚ))) :
    rowOK w ⟨lower, upper, blocks.flatten⟩ = checkRowEntryBlocks w lower upper blocks := by
  have checkedEntries : entriesOK w blocks.flatten = blocks.all (entriesOK w) := by
    induction blocks with
    | nil => rfl
    | cons block rest ih =>
      simp only [List.flatten_cons, entriesOK, List.all_append, List.all_cons, ← ih]
  simp only [rowOK, checkRowEntryBlocks, activity_flatten, checkedEntries]

theorem checkSingletonRow_of_blocks (w : PrimalWitness) (row : Row)
    (blocks : List (List (Nat × ℚ))) (entries : row.entries = blocks.flatten)
    (checked : checkRowEntryBlocks w row.lower row.upper blocks = true) :
    [row].all (rowOK w) = true := by
  obtain ⟨lower, upper, coefficients⟩ := row
  change coefficients = blocks.flatten at entries
  subst coefficients
  simpa only [List.all_cons, List.all_nil, Bool.and_true, checkRowEntryBlocks_flatten] using checked

theorem rowOK_sound {w : PrimalWitness} {row : Row} (h : rowOK w row = true) :
    InBounds row.lower row.upper (Activity row.entries w.assignment) := by
  rw [← activity_correct]
  exact boundsOK_sound (Bool.and_eq_true_iff.mp h).2

theorem objective_correct (m : Mip) (w : PrimalWitness) :
    (objective m w : ℝ) = m.CanonicalObjective w.assignment := by
  cases sense : m.sense <;>
    simp [objective, Mip.CanonicalObjective, Mip.Objective, sense, activity_correct]

theorem checked_sound (m : Mip) (w : PrimalWitness) (claimed : ℚ)
    (columns : checkColumnsFrom w 0 m.columns = true)
    (rows : m.rows.all (rowOK w) = true)
    (target : objectiveOK m w claimed = true) :
    m.Feasible w.assignment ∧ m.CanonicalObjective w.assignment = (claimed : ℝ) := by
  constructor
  · constructor
    · intro i column atIndex
      simpa using columns_sound columns i column atIndex
    · intro row member
      exact rowOK_sound (List.all_eq_true.mp rows row member)
  · rw [← objective_correct]
    have equal : objective m w = claimed := of_decide_eq_true (Bool.and_eq_true_iff.mp target).2
    rw [equal]

theorem check_sound (m : Mip) (w : PrimalWitness) (claimed : ℚ)
    (h : check m w claimed = true) :
    ∃ x, m.Feasible x ∧ m.CanonicalObjective x = (claimed : ℝ) := by
  have all : ((shapeOK w m.columns.length && checkColumnsFrom w 0 m.columns) &&
      m.rows.all (rowOK w) && objectiveOK m w claimed) = true := h
  rcases Bool.and_eq_true_iff.mp all with ⟨left, value⟩
  rcases Bool.and_eq_true_iff.mp left with ⟨shapeAndColumns, rows⟩
  exact ⟨w.assignment, checked_sound m w claimed (Bool.and_eq_true_iff.mp shapeAndColumns).2 rows value⟩

theorem disproves_sound (m : Mip) (w : PrimalWitness) (claimed bound : ℚ)
    (h : disproves m w claimed bound = true) :
    ∃ x, m.Feasible x ∧ m.CanonicalObjective x < (bound : ℝ) := by
  rcases Bool.and_eq_true_iff.mp h with ⟨checked, below⟩
  obtain ⟨x, feasible, equal⟩ := check_sound m w claimed checked
  refine ⟨x, feasible, ?_⟩
  rw [equal]
  exact_mod_cast (of_decide_eq_true below : claimed < bound)

theorem check_sound_of_parts (m : Mip) (w : PrimalWitness) (claimed : ℚ)
    (shape : shapeOK w m.columns.length = true)
    (columns : checkColumnsFrom w 0 m.columns = true)
    (rows : m.rows.all (rowOK w) = true)
    (target : objectiveOK m w claimed = true) :
    ∃ x, m.Feasible x ∧ m.CanonicalObjective x = (claimed : ℝ) :=
  check_sound m w claimed (by simp [check, shape, columns, rows, target])

/-- Use independently checked pieces so elaboration need not reduce the whole
    sparse model in a single goal. The pieces remain tied to the original model. -/
theorem disproves_sound_of_parts (m : Mip) (w : PrimalWitness) (claimed bound : ℚ)
    (shape : shapeOK w m.columns.length = true)
    (columns : checkColumnsFrom w 0 m.columns = true)
    (rows : m.rows.all (rowOK w) = true)
    (target : objectiveOK m w claimed = true)
    (below : claimed < bound) :
    ∃ x, m.Feasible x ∧ m.CanonicalObjective x < (bound : ℝ) :=
  disproves_sound m w claimed bound (by simp [disproves, check, shape, columns, rows, target, below])

end PrimalWitness

end Rift
