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
  IO.FS.writeFile "GlobalBest.txt" (toString s.cost ++ "\n" ++ toString s.sel)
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
  let (opts, d, rows, objective) ← readInputs args.head!
  let multiplicity := rows.map fun xs => (rows.filter (· == xs)).size
  let mut cheapest := Array.replicate d.size 100000000000
  for o in opts do
    for (r,v) in o.cover do
      cheapest := cheapest.modify r (min (o.cents / v))
  let all := (Array.range opts.size).filter (fun i => i != objective)
  let base := d.mapIdx fun r v => max 1 ((cheapest[r]! / 10000) / (1 + multiplicity[r]!/3) + 100000 / v)
  let base2 := d.mapIdx fun r v => max 1 ((cheapest[r]! / 1000) / (1 + multiplicity[r]!/2) + 200000 / v)
  let mut best := {emptySol d.size with cost := 150000000000}
  let start ← IO.monoMsNow
  for i in [:3000] do
    let seed := scramble (813319 + i.toUInt64 * 3279121)
    let wBase := if i%3 == 0 then base2 else base
    let ws := d.mapIdx (fun r _ => wBase[r]! * (60 + (scramble (seed + r.toUInt64)).toNat % (20+i%80))/100)
    let mut s := best
    let mut rng := seed
    if best.sel.isEmpty || i%5 == 0 then
      s := emptySol d.size
    else
      let count := 3+i%12
      for _ in [:count] do
        rng := scramble (rng+6364136223846793005)
        s := withoutOption s opts[s.sel[rng.toNat%s.sel.size]!]!
    for j in [:40] do
      let need := d.mapIdx (fun r v => v-s.act[r]!)
      let n := need.foldl (fun m v => m + if v>0 then 1 else 0) 0
      if n <= 7+i%12 || s.cost > best.cost then break
      let mut price := 1
      let mut merit := 0
      let mut choice := opts.size
      let off := (scramble (seed+j.toUInt64)).toNat % all.size
      let count := 2000 + (i%5)*2000
      for k in [:count] do
        let id := all[(off+k)%all.size]!
        let o := opts[id]!
        if !s.used[o.group]! then
          let gain := o.cover.foldl (fun t (r,v) => t + min v need[r]! * ws[r]!) 0
          let p := o.cents/10000
          if gain*price > merit*p then
            price := p
            merit := gain
            choice := id
      if choice == opts.size then break
      s := withOption s opts[choice]!
    if let some sol := repair s opts d rows ws seed (i%35) (best.cost + 400000000) then
      if sol.cost < best.cost then
        best := sol
        IO.println s!"GLOBAL {i} {sol.cost} {(← IO.monoMsNow)-start}ms"
        saveProgress best opts d objective
        if best.cost < 40465521000 then return
    if i%10 == 0 then
      IO.FS.writeFile "GlobalState.txt" s!"{i} best {best.cost} time {(← IO.monoMsNow)-start}"
