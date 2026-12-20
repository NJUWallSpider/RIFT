import RIFT
import Mathlib.Algebra.Order.BigOperators.Group.List

open RIFT
namespace LargeTransfer

-- Keep both the enumeration and the table abstract during the proof.
-- Fixing the enumeration alone can already trigger deep kernel reduction.
section
variable {I : Type} (s : IndexSpace I) (c : I × I → Rat)

def build : Model (I × I) where
  index := .prod s s
  column p := ⟨s!"x{(s.encode p.1).val}/{(s.encode p.2).val}", .binary⟩
  objective := ⟨.min, Affine.sum s fun i =>
    Affine.sum s fun j => c (i, j) * Affine.var (i, j)⟩

def reduced : Model I where
  index := s
  column i := ⟨s!"t{(s.encode i).val}", .real (.finite 0) .posInf⟩
  objective := ⟨.min, Affine.sum s fun i => Affine.var i⟩

noncomputable def projectCost (x : Assignment (I × I)) (i : I) : ℝ :=
  ((Indices.elems s).map fun j => (c (i, j) : ℝ) * x (i, j)).sum

theorem costsFor (x : Assignment (I × I)) :
    (reduced s).denote.objective (projectCost s c x) = (build s c).denote.objective x := by
  simp [build, reduced, Model.denote, Objective.eval, normalizeSense, projectCost]

noncomputable def relaxGrid (hc : ∀ p, 0 ≤ c p) :
    Relaxation (build s c).denote (reduced s).denote where
  map := projectCost s c
  feasible_preserved x hx := by
    constructor
    · intro i
      simp [reduced, Domain.denote, LowerBound.holds, UpperBound.holds]
      apply List.sum_nonneg
      intro t ht
      obtain ⟨j, _, rfl⟩ := List.mem_map.mp ht
      apply mul_nonneg (Rat.cast_nonneg.mpr (hc _))
      have h := domain_holds_of_feasible hx (i, j)
      simp [build, Domain.denote] at h
      rcases h with h | h <;> simp [h]
    · simp [reduced]
  objective_le x _ := (costsFor s c x).le

theorem reducedBound : IsLowerBound (reduced s).denote 0 := by
  intro y hy
  simp [reduced, Model.denote, Objective.eval, normalizeSense]
  apply List.sum_nonneg
  intro t ht
  obtain ⟨i, _, rfl⟩ := List.mem_map.mp ht
  have h := domain_holds_of_feasible hy i
  simpa [reduced, Domain.denote, LowerBound.holds, UpperBound.holds] using h

end

def sites := IndexSpace.fin 231
abbrev Site := Fin 231
abbrev GridKey := Site × Site
def weights : Array Rat := (Array.range (231 * 231)).map fun i => ((i * 3 + 17 : Nat) : Rat) / 100
def price (p : GridKey) := weights[p.1.val * 231 + p.2.val]!
def baseModel := build sites price

theorem price_nonneg (p : GridKey) : 0 ≤ price p := by
  have hi : p.1.val * 231 + p.2.val < weights.size := by
    simp only [weights, Array.size_map, Array.size_range]
    omega
  unfold price
  rw [getElem!_pos weights _ hi]
  simp only [weights, Array.getElem_map, Array.getElem_range]
  exact div_nonneg (Nat.cast_nonneg _) (by norm_num)

-- Check the instantiated models against the original, independently written objectives.
def row (c : GridKey → Rat) (i : Site) := Affine.sum sites fun j => c (i, j) * Affine.var (i, j)
def score (c : GridKey → Rat) := Affine.sum sites (row c)

noncomputable def contribution (c : GridKey → Rat) (x : Assignment GridKey) (i : Site) : ℝ :=
  ((Indices.elems sites).map fun j => (c (i, j) : ℝ) * x (i, j)).sum

def detailed : Model GridKey where
  index := .prod sites sites
  column i := ⟨s!"x{i.1.val}/{i.2.val}", .binary⟩
  objective := ⟨.min, score price⟩
def compact : Model Site where
  index := sites
  column i := ⟨s!"t{i.val}", .real (.finite 0) .posInf⟩
  objective := ⟨.min, Affine.sum sites fun i => Affine.var i⟩

-- Check both senses directly on the concrete objective. A generic lemma would
-- hide kernel reduction of the 231 × 231 terms during definitional equality.
theorem minObjective (x : Assignment GridKey) :
    detailed.denote.objective x = (score price).eval x := rfl

-- Use tactic-mode rfl here so elaborating the negation does not force the sum.
theorem maxObjective (x : Assignment GridKey) :
    (detailed.withObjective ⟨.max, score price⟩).denote.objective x =
      -(score price).eval x := by rfl

theorem sameModel : baseModel = detailed := rfl
theorem sameReduced : reduced sites = compact := rfl
theorem costs (x : Assignment GridKey) :
    compact.denote.objective (contribution price x) = detailed.denote.objective x :=
  costsFor sites price x

theorem transfer {L : ℝ} (hb : IsLowerBound compact.denote L) :
    IsLowerBound baseModel.denote L :=
  (relaxGrid sites price price_nonneg).transferLowerBound hb

theorem lower : IsLowerBound baseModel.denote 0 := transfer (reducedBound sites)

#print axioms minObjective
#print axioms maxObjective
#print axioms sameModel
#print axioms sameReduced
#print axioms costsFor
#print axioms costs
#print axioms relaxGrid
#print axioms transfer
#print axioms lower
end LargeTransfer
