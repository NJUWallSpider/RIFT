import Generated
import Mathlib.Tactic.Linarith
import Mathlib.Tactic.NormNum
open Rift
def expected : Rift.MPS :=
  ⟨false, #[⟨"X", true, some 0, some 2⟩, ⟨"Y", true, some 0, some 1⟩],
    #[⟨"DEMAND", #[(0,1),(1,1)], some 3, none⟩], #[(0,1),(1,2)], 0⟩

set_option maxRecDepth 8192
set_option maxHeartbeats 3000000
theorem RiftProof.goal : Contract := by
  have ok : Rift.parseMPS original = some expected := by decide +kernel
  refine ⟨expected, ok, rfl, ?_, ?_⟩
  · intro x hx
    have h := hx.2 expected.rows[0] (by simp [expected])
    have h0 := (hx.1 ⟨0, by decide⟩).1
    norm_num [expected, within, dot, MPS.value] at h h0 ⊢
    linarith
  · refine ⟨fun j => if j = 0 then 2 else 1, ⟨?_, ?_⟩, ?_⟩
    · rintro ⟨j,hj⟩
      change j < 2 at hj
      have : j = 0 ∨ j = 1 := by omega
      rcases this with rfl | rfl
      · refine ⟨?_, fun _ => ⟨2, ?_⟩⟩ <;> norm_num [expected, within]
      · refine ⟨?_, fun _ => ⟨1, ?_⟩⟩ <;> norm_num [expected, within]
    · norm_num [expected, within, dot]
    · norm_num [expected, MPS.value, dot]
