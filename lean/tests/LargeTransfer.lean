import Transfer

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
  unfold score
  apply evalSumEq
  intro i
  exact (affine_eval_var i _).trans
    (evalSum sites x (fun j => c (i, j) * Affine.var (i, j))
      (fun j => (c (i, j) : ℝ) * x (i, j))
      (fun j => (affine_eval_mul (c (i, j)) _ x).trans
        (congrArg ((c (i, j) : ℝ) * ·) (affine_eval_var (i, j) x)))).symm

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

theorem costs (x : Assignment GridKey) :
    compact.denote.objective (contribution price x) = detailed.denote.objective x :=
  minCostEq compact detailed (Affine.sum sites fun i => Affine.var i) (score price)
    rfl rfl (contribution price x) x (dotProjected price x)

#print axioms costs
end LargeTransfer
