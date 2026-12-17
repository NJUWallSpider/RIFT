def valid (m : Rift.MPS) : Bool :=
  decide (m.maximize = false ∧ m.offset = 0 ∧
    ∀ e ∈ m.objective.toList, 0 ≤ e.2 ∧ (m.cols[e.1]?).map Rift.Domain.lo = some (some 0))

def check (s : String) : Bool :=
  match Rift.parseMPS s with
  | some m => valid m
  | none => false
