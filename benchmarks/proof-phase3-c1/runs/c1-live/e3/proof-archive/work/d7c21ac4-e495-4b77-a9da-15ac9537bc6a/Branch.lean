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
  IO.FS.writeFile "BranchBest.txt" (toString s.cost ++ "\n" ++ toString s.sel)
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

def lack (s : Sol) (d : Array Nat) : Array Nat :=
  d.mapIdx (fun i v => v - s.act[i]!)

def damage (o : OptionData) (s : Sol) (d weights : Array Nat) : Nat :=
  o.cover.foldl (fun t (i,k) =>
    t + (k - (s.act[i]! - d[i]!)) * weights[i]!) 0

def scanAdd (s : Sol) (opts : Array OptionData) (ns ws : Array Nat)
    (pool : Array Nat) (seed : UInt64) (last : Nat) : Nat := Id.run do
  let mut best := opts.size
  let mut bestGain := 0
  let mut bestCost := 1
  let start := seed.toNat % pool.size
  let count := min pool.size (400 + seed.toNat % 1200)
  for offset in [:count] do
    let j := pool[(start+offset)%pool.size]!
    let o := opts[j]!
    if !s.used[o.group]! && j != last then
      let gain := o.cover.foldl (fun t (i,v) => t + min v ns[i]! * ws[i]!) 0
      let c := o.cents / 10000
      if gain*bestCost > bestGain*c then
        best := j
        bestGain := gain
        bestCost := c
  return best

def erase (s : Sol) (opts : Array OptionData) (d ws : Array Nat) (forbid : Nat) (seed : UInt64) : Nat := Id.run do
  let mut best := opts.size
  let mut bestLoss := 0
  let mut bestCost := 1
  for j in s.sel do
    let o := opts[j]!
    if j != forbid then
      let loss := damage o s d ws
      let c := o.cents / 100000 * (100 + ((scramble (seed+j.toUInt64)).toNat % 25))
      if best == opts.size || loss*bestCost < bestLoss*c then
        best := j
        bestLoss := loss
        bestCost := c
  return best

def readSeed (opts : Array OptionData) (demand : Array Nat) : IO Sol := do
  let seed ← IO.FS.readFile "SearchBest.txt"
  let idx := ((seed.splitOn "\n")[1]!).replace "#[" "" |>.replace "]" "" |>.splitOn ", "
  return idx.foldl (fun s j => withOption s opts[j.toNat!]!) (emptySol demand.size)

def candidates (s : Sol) (opts : Array OptionData) (d : Array Nat) (rows : Array (Array Nat))
    (ws : Array Nat) (budget width : Nat) : Array Nat := Id.run do
  let ns := lack s d
  let mut target := d.size
  let mut importance := 0
  let mut total := 0
  for r in [:d.size] do
    if ns[r]! > 0 then
      let p := (10000+20000*ns[r]!/d[r]!) / (30+rows[r]!.size)
      if p > importance then
        importance := p
        target := r
      total := total + ns[r]! * ws[r]!
  if target == d.size then return #[]
  let mut top : Array (Nat × Nat × Nat) := #[]
  for j in rows[target]! do
    let o := opts[j]!
    if o.cents <= budget && !s.used[o.group]! then
      let gain := o.cover.foldl (fun t (r,v) => t + min v ns[r]! * ws[r]!) 0
      if gain == total then
        let c := o.cents
        if top.isEmpty || top[0]!.2.1 < total || c < top[0]!.2.2 then
          top := #[(j,total,c)]
      else if top.isEmpty || top[0]!.2.1 < total then
        let c := o.cents
        if top.size < width || gain*top.back!.2.2 > top.back!.2.1*c then
          top := top.push (j,gain,c)
          let mut k := top.size-1
          for _ in [:k] do
            let prev := top[k-1]!
            if gain*prev.2.2 <= prev.2.1*c then break
            top := (top.set! k prev).set! (k-1) (j,gain,c)
            k := k-1
          if top.size > width then top := top.pop
  return top.map (·.1)

def descend (start : Sol) (opts : Array OptionData) (d : Array Nat) (rs : Array (Array Nat))
    (ws : Array Nat) (limit width steps : Nat) : Option Sol := Id.run do
  let mut bound := limit
  let mut result := none
  let mut pending := [start]
  for _ in [:steps] do
    match pending with
    | [] => break
    | s :: rest =>
      pending := rest
      if s.cost < bound then
        if d.zipIdx.all (fun (v,r) => v <= s.act[r]!) then
          let sol := trimSolution s opts d
          bound := sol.cost
          result := some sol
        else
          let cs := candidates s opts d rs ws (bound-s.cost-1) width
          pending := cs.toList.map (fun j => withOption s opts[j]!) ++ pending
  return result

def seedFrom (file : String) (opts : Array OptionData) (demand : Array Nat) : IO Sol := do
  let seed ← IO.FS.readFile file
  let idx := ((seed.splitOn "\n")[1]!).replace "#[" "" |>.replace "]" "" |>.splitOn ", "
  return idx.foldl (fun s j => withOption s opts[j.toNat!]!) (emptySol demand.size)

def main (args : List String) : IO Unit := do
  let (opts, d, rows, objective) ← readInputs args.head!
  let mut best ← seedFrom "SearchBest.txt" opts d
  let start ← IO.monoMsNow
  for i in [:6000] do
    if i%30 == 0 then
      for file in ["BalanceBest.txt", "SearchBest.txt"] do
        if ← System.FilePath.pathExists file then
          let trial ← seedFrom file opts d
          if trial.cost < best.cost then best := trial
    let seed := scramble (113219 + i.toUInt64 * 1802731)
    let mut s := best
    let mut rng := seed
    let count := if i%11 < 6 then 1 + i%4 else 5 + seed.toNat%7
    for _ in [:count] do
      rng := scramble (rng+6364136223846793005)
      s := withoutOption s opts[s.sel[rng.toNat%s.sel.size]!]!
    let ws := d.mapIdx (fun r v => (9500 + (scramble (seed+r.toUInt64)).toNat % 4500) / v)
    if let some ans := descend s opts d rows ws best.cost (2+i%8) (20+i%40) then
      best := ans
      IO.println s!"BRANCH {i} {ans.cost} {(← IO.monoMsNow)-start}ms"
      saveProgress best opts d objective
      if best.cost < 40465521000 then return
    if i%15 == 0 then
      IO.FS.writeFile "BranchState.txt" s!"{i} best {best.cost} time {(← IO.monoMsNow)-start}"
