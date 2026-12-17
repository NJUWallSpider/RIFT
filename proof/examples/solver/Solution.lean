import Generated
open Rift
set_option maxRecDepth 8192
set_option maxHeartbeats 3000000
theorem RiftProof.goal : Contract := by
  rintro ⟨m, hm, h⟩
  refine ⟨m, hm, ?_, h⟩
  have he : parseMPS aux0 = some
    (MPS.mk false #[⟨"X", true, some 0, some 2⟩]
      #[⟨"DEMAND", #[(0,1)], some 3, none⟩] #[(0,1)] 0) := by decide +kernel
  rw [hm] at he
  cases he
  rfl
