import RIFT

open RIFT

-- The two objectives have different shapes. Comparing them by definitional
-- equality alone forces reduction of a concrete 231 × 231 coefficient table.
namespace LargeTransfer

def sites := IndexSpace.fin 231
abbrev Site := Fin 231
abbrev GridKey := Site × Site
def row (c : GridKey → Rat) (i : Site) := Affine.sum sites fun j => c (i, j) * Affine.var (i, j)
def score (c : GridKey → Rat) := Affine.sum sites (row c)

noncomputable def contribution (c : GridKey → Rat) (x : Assignment GridKey) (i : Site) : ℝ :=
  ((Indices.elems sites).map fun j => (c (i, j) : ℝ) * x (i, j)).sum

theorem dotProjected (c : GridKey → Rat) (x : Assignment GridKey) :
    (Affine.sum sites (fun i => Affine.var i)).eval (contribution c x) =
      (score c).eval x := by
  simp only [score, row, affine_eval_sum, affine_eval_var, affine_eval_mul, contribution]

def weights : Array Rat := (Array.range (231 * 231)).map fun i => ((i * 3 + 17 : Nat) : Rat) / 100
def price (p : GridKey) := weights[p.1.val * 231 + p.2.val]!
def detailed : Model GridKey where
  index := .prod sites sites
  column i := ⟨s!"x{i.1.val}/{i.2.val}", .binary⟩
  objective := ⟨.min, score price⟩
def compact : Model Site where
  index := sites
  column i := ⟨s!"t{i.val}", .real (.finite 0) .posInf⟩
  objective := ⟨.min, Affine.sum sites fun i => Affine.var i⟩

private theorem objective_min {V : Type} (m : Model V) (f : Affine V)
    (h : m.objective = ⟨.min, f⟩) (x : Assignment V) : m.denote.objective x = f.eval x := by
  change m.objective.eval x = _
  rw [h]
  rfl

theorem costs (x : Assignment GridKey) :
    compact.denote.objective (contribution price x) = detailed.denote.objective x := by
  rw [objective_min compact (Affine.sum sites fun i => Affine.var i) rfl,
    objective_min detailed (score price) rfl]
  exact dotProjected price x

#print axioms costs
end LargeTransfer
