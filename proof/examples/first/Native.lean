def expected : Rift.MPS :=
  ⟨false, #[⟨"X", true, some 0, some 2⟩, ⟨"Y", true, some 0, some 1⟩],
    #[⟨"DEMAND", #[(0,1),(1,1)], some 3, none⟩], #[(0,1),(1,2)], 0⟩

def check (s : String) : Bool := decide (Rift.parseMPS s = some expected)
