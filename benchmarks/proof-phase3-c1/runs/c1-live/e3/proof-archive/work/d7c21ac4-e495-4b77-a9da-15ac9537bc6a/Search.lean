import Lean

open Lean

structure OptionData where
  id : Nat
  group : Nat
  cents : Nat
  cover : Array (Nat × Nat)
  deriving Inhabited

def must (a : Except String α) : IO α := IO.ofExcept a

def entryInt (s : String) (multiplier : Nat) : Int :=
  match s.splitOn "/" with
  | [n,d] => n.toInt!.mul multiplier / d.toInt!
  | _ => s.toInt!.mul multiplier

def readInputs (path : String) : IO (Array OptionData × Array Nat × Array (Array Nat) × Nat) := do
  let doc ← must (Json.parse (← IO.FS.readFile path))
  let rows ← must ((← must (doc.getObjVal? "rows")).getArr?)
  let columns ← must ((← must (doc.getObjVal? "columns")).getArr?)
  let matrix ← must (doc.getObjVal? "matrix")
  let offsets : Array Nat ← must (matrix.getObjValAs? (Array Nat) "offsets")
  let indices : Array Nat ← must (matrix.getObjValAs? (Array Nat) "indices")
  let values : Array String ← must (matrix.getObjValAs? (Array String) "values")
  let mut group := Array.replicate columns.size 0
  let mut costs := Array.replicate columns.size 0
  let mut cover := Array.replicate columns.size (#[] : Array (Nat × Nat))
  let mut byRow := #[]
  let mut demands := #[]
  let mut nextGroup := 0
  let mut objective := 0
  for i in [:rows.size] do
    let lower ← must (rows[i]!.getObjValAs? (Option String) "lower")
    let upper ← must (rows[i]!.getObjValAs? (Option String) "upper")
    let first := offsets[i]!
    let last := offsets[i+1]!
    match lower, upper with
    | none, some "1" =>
      for k in [first:last] do
        group := group.set! indices[k]! nextGroup
      nextGroup := nextGroup+1
    | some "0", some "0" =>
      for k in [first:last] do
        let c := entryInt values[k]! 100
        if c > 0 then
          objective := indices[k]!
        else
          costs := costs.set! indices[k]! (-c).toNat
    | some rhs, none =>
      let mut opt := #[]
      let d := rhs.toNat!
      let r := demands.size
      demands := demands.push d
      for k in [first:last] do
        let j := indices[k]!
        let v := min d (values[k]!).toNat!
        cover := cover.modify j (·.push (r,v))
        opt := opt.push j
      byRow := byRow.push opt
    | _, _ => throw (IO.userError "unexpected bounds")
  let options := (Array.range columns.size).map fun j => ⟨j, group[j]!, costs[j]!, cover[j]!⟩
  IO.println s!"Columns {columns.size}, covers {demands.size}, groups {nextGroup}, objective {objective}"
  IO.println s!"Demand range {demands.foldl min 100}, {demands.foldl max 0}; cheapest {costs.foldl (fun a b => if b == 0 then a else min a b) 100000000000}"
  return (options,demands,byRow,objective)

structure Sol where
  sel : Array Nat
  used : Array Bool
  act : Array Nat
  cost : Nat
  deriving Inhabited

def emptySol (m : Nat) : Sol := ⟨#[], Array.replicate 437 false, Array.replicate m 0, 0⟩

def withOption (s : Sol) (o : OptionData) : Sol :=
  ⟨s.sel.push o.id, s.used.set! o.group true, o.cover.foldl (fun a (r,v) => a.modify r (·+v)) s.act, s.cost+o.cents⟩

def withoutOption (s : Sol) (o : OptionData) : Sol :=
  ⟨s.sel.filter (· != o.id), s.used.set! o.group false, o.cover.foldl (fun a (r,v) => a.modify r (·-v)) s.act, s.cost-o.cents⟩

def scramble (a : UInt64) : UInt64 :=
  let x := (a ^^^ (a >>> 30)) * 13787848793156543929
  let x := (x ^^^ (x >>> 27)) * 10723151780598845931
  x ^^^ (x >>> 31)

def trimSolution (s : Sol) (options : Array OptionData) (demand : Array Nat) : Sol := Id.run do
  let mut sol := s
  for j in s.sel.qsort (fun a b => options[a]!.cents >= options[b]!.cents) do
    let o := options[j]!
    if o.cover.all (fun (r,v) => demand[r]! + v ≤ sol.act[r]!) then
      sol := withoutOption sol o
  return sol

def repair (start : Sol) (options : Array OptionData) (demand : Array Nat)
    (byRow : Array (Array Nat)) (rowWeight : Array Nat) (seed : UInt64)
    (randomness cutoff : Nat) : Option Sol := Id.run do
  let mut s := start
  for step in [:100] do
    let mut need := Array.replicate demand.size 0
    let mut target := demand.size
    let mut priority := 0
    for i in [:demand.size] do
      let n := demand[i]! - s.act[i]!
      if n > 0 then
        need := need.set! i n
        let p := rowWeight[i]! * (120+n*100/demand[i]!) * (12000 / (80+byRow[i]!.size))
        if p > priority then
          target := i
          priority := p
    if target == demand.size then
      return some (trimSolution s options demand)
    if s.cost >= cutoff then
      return none
    let mut choice := options.size
    let mut merit := 0
    let mut price := 1
    let salt := scramble (seed + step.toUInt64 * 6364136223846793005)
    let budget := cutoff-s.cost
    for j in byRow[target]! do
      let o := options[j]!
      if o.cents <= budget && !s.used[o.group]! then
        let mut score := 0
        for (row,v) in o.cover do
          score := score + (min v need[row]!) * rowWeight[row]!
        let noise := if randomness == 0 then 0 else (scramble (salt + j.toUInt64)).toNat % (randomness + 1)
        score := score * (100+noise)
        let c := o.cents / 16000
        if score * price > merit * c then
          merit := score
          price := c
          choice := j
    if choice == options.size then
      return none
    s := withOption s options[choice]!
  return none

def saveProgress (s : Sol) (options : Array OptionData) (demand : Array Nat) (objective : Nat) : IO Unit := do
  let replay := s.sel.foldl (fun so j => withOption so options[j]!) (emptySol demand.size)
  if !demand.zipIdx.all (fun (d,r) => d ≤ replay.act[r]!) then
    throw (IO.userError "infeasible cover")
  if s.sel.size != ((Array.range 437).filter (fun i => replay.used[i]!)).size || s.cost != replay.cost then
    throw (IO.userError "infeasible group or mismatched cost")
  IO.FS.writeFile "SearchBest.txt" (toString s.cost ++ "\n" ++ toString s.sel)
  if replay.cost < 40465521000 then
    let mut values : Array Json := Array.replicate options.size (toJson ("0" : String))
    for j in s.sel do
      values := values.set! j (toJson ("1" : String))
    let gcd := s.cost.gcd 100
    let z := if gcd == 100 then toString (s.cost/100) else s!"{s.cost/gcd}/{100/gcd}"
    values := values.set! objective (toJson z)
    let data := Json.mkObj [
      ("task_id", toJson ("d7c21ac4-e495-4b77-a9da-15ac9537bc6a" : String)),
      ("model_hash", toJson ("3ee38ec5256a59e32236dd7fb7ee5ffc857a41918276bd29710e33a5ce94998c" : String)),
      ("target_hash", toJson ("5e1977f9fca3f2620df27597e0af5ff38f805ed115e985b479d8bfd4abd4073f" : String)),
      ("objective", toJson z), ("values", Json.arr values)]
    IO.FS.writeFile "Witness.proposal.json" data.compress

def main (args : List String) : IO Unit := do
  let (opts, demand, rows, objective) ← readInputs args.head!
  let mut best := {emptySol demand.size with cost := 1000000000000}
  let mut current := best
  let mut streak := 0
  let start ← IO.monoMsNow
  for i in [:20000] do
    let seed := scramble (995913 + i.toUInt64 * 362436069)
    let mut s := current
    let mut rng := seed
    if best.sel.isEmpty || i%90 == 1 then
      s := emptySol demand.size
    else
      let num := if streak > 80 then 7 + rng.toNat%8 else 2 + rng.toNat%8
      for _ in [:num] do
        rng := scramble (rng+6364136223846793005)
        if !s.sel.isEmpty then
          s := withoutOption s opts[s.sel[rng.toNat%s.sel.size]!]!
    let ws := demand.zipIdx.map fun (d,r) =>
      let noise := (scramble (seed + r.toUInt64)).toNat % (if i % 9 == 0 then 300 else 100)
      (10000+noise*80)/d
    let budget := if s.sel.isEmpty then 2*best.cost else min (best.cost+4000000000) (current.cost+if streak < 70 then 1600000000 else 2400000000)
    if let some ans := repair s opts demand rows ws (scramble seed) (10+i%9*9) budget then
      if ans.cost < best.cost then
        best := ans
        streak := 0
        IO.println s!"BEST {i} {best.cost} [{best.sel.size}] {(← IO.monoMsNow)-start}ms"
        saveProgress best opts demand objective
        if best.cost < 40465521000 then
          return
      let threshold := if streak%31 < 22 then 0 else (20000000*(streak%31-21))
      if ans.cost <= current.cost + threshold || (streak > 100 && ans.cost < best.cost + 2500000000) then
        current := ans
        if streak > 100 then streak := 35
    streak := streak+1
    if streak % 60 == 0 then current := best
    if i%200 == 0 then
      IO.println s!"Step {i} current {current.cost} best {best.cost} {(← IO.monoMsNow)-start}ms"
