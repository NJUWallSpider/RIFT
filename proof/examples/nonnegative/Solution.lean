import Generated
import Mathlib.Tactic.NormNum
open Rift Computations

theorem certificate (s : String) (h : check s = true) :
    onInput s (fun m => m.maximize = false ∧ m.bound (0 : Rat)) := by
  unfold check at h
  cases hm : parseMPS s with
  | none =>
    rw [hm] at h
    contradiction
  | some m =>
    rw [hm] at h
    change valid m = true at h
    unfold valid at h
    obtain ⟨sense, offset, data⟩ := of_decide_eq_true h
    refine ⟨m, hm, sense, ?_⟩
    intro x hx
    have nonneg (xs : List (Nat × Rat))
        (ok : ∀ e ∈ xs, 0 ≤ e.2 ∧ (m.cols[e.1]?).map Domain.lo = some (some 0))
        (a : ℝ) (ha : 0 ≤ a) :
        0 ≤ xs.foldl (fun t e => t + (e.2 : ℝ) * x e.1) a := by
      induction xs generalizing a with
      | nil => exact ha
      | cons e es ih =>
        apply ih (fun f hf => ok f (List.mem_cons_of_mem _ hf))
        obtain ⟨coeff,lo⟩ := ok e (by simp)
        have hj : e.1 < m.cols.size := by
          by_contra bad
          simp [Array.getElem?_eq_none (Nat.le_of_not_lt bad)] at lo
        rw [Array.getElem?_eq_getElem hj] at lo
        have hl : m.cols[e.1].lo = some 0 := Option.some.inj lo
        have hb := (hx.1 ⟨e.1, hj⟩).1.1 0 hl
        apply add_nonneg ha
        apply mul_nonneg
        · exact_mod_cast coeff
        · simpa using hb
    simpa [sense, MPS.value, offset, dot] using nonneg m.objective.toList data 0 le_rfl

theorem RiftProof.goal : Contract := certificate original
