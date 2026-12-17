module
public import Std
public section

/-! Linear MPS, whitespace-delimited, one data set per section. Row and column
    indices follow first occurrence. All finite input quantities are rationals. -/
namespace Rift

structure Domain where
  name : String
  integral : Bool
  lo : Option Rat := some 0
  hi : Option Rat := none
  deriving Repr, DecidableEq, Inhabited

abbrev Terms := Array (Nat × Rat)
structure Row where
  name : String
  terms : Terms
  lo : Option Rat
  hi : Option Rat
  deriving Repr, DecidableEq, Inhabited

structure MPS where
  maximize : Bool
  cols : Array Domain
  rows : Array Row
  objective : Terms
  offset : Rat
  deriving Repr, DecidableEq, Inhabited

private def unsigned (s : String) : Option Nat := do
  guard (!s.isEmpty && s.length ≤ 4096 && s.toList.all Char.isDigit)
  return s.toList.foldl (fun n c => 10*n + (c.toNat - 48)) 0

private def sign (s : String) : Int × String :=
  if s.startsWith "-" then (-1, String.ofList s.toList.tail)
  else if s.startsWith "+" then (1, String.ofList s.toList.tail) else (1,s)

def decimal (text : String) : Option Rat := do
  let (sgn,v) := sign text
  let parts := (v.toList.splitOnP fun c => ['e','E','d','D'].contains c).map String.ofList
  let (mant,exp) ← match parts with
    | [m] => some (m, (0 : Int))
    | [m,e] => do
      let (es,ds) := sign e
      let n ← unsigned ds
      guard (n ≤ 4096)
      pure (m, es * Int.ofNat n)
    | _ => none
  let (digits,places) ← match (mant.toList.splitOn '.').map String.ofList with
    | [a,b] => some (a ++ b, b.length)
    | [a] => some (a,0)
    | _ => none
  let n ← unsigned digits
  let shift := exp - Int.ofNat places
  let q : Rat := (sgn * Int.ofNat n : Int)
  return if shift < 0 then q / (10 ^ shift.natAbs) else q * (10 ^ shift.natAbs)

private structure Raw where
  name : String
  kind : String
  terms : Terms := #[]
  rhs : Option Rat := none
  span : Option Rat := none
  deriving Inhabited

private def bounds (r : Raw) : Option Rat × Option Rat :=
  let b := r.rhs.getD 0
  match r.span with
  | none =>
    if r.kind == "G" then (some b, none)
    else if r.kind == "L" then (none, some b) else (some b,some b)
  | some d =>
    let w := if d < 0 then -d else d
    if r.kind == "G" || (r.kind == "E" && d ≥ 0) then (some b, some (b+w))
    else (some (b-w),some b)

private def setName (old : Option String) (s : String) : Option (Option String) := do
  guard (old.isNone || old == some s)
  return some s

private def pairs : List String → Option (List (String × String))
  | [i,x] => some [(i,x)]
  | [i,x,j,y] => some [(i,x),(j,y)]
  | _ => none

private def fields (s : List Char) : List String :=
  (s.splitOnP Char.isWhitespace).filterMap (fun t =>
    if t.isEmpty then none else some (String.ofList t)) |>.takeWhile (!·.startsWith "$")

private def dir (v : String) : Option Bool := do
  guard (["MIN","MAX","MINIMIZE","MAXIMIZE"].contains v)
  return v.startsWith "MAX"

local instance : Ord (Nat × Nat) := ⟨compareLex (fun a b => compare a.1 b.1)
  (fun a b => compare a.2 b.2)⟩

def parseMPS (text : String) : Option MPS := do
  -- NAME, ROWS, COLUMNS, RHS, RANGES, BOUNDS, ENDATA and pending header values.
  let mut phase := 0
  let mut named := false
  let mut sense : Option Bool := none
  let mut obj : Option String := none
  let mut first : Option String := none
  let mut rs : Array Raw := #[]
  let mut cs : Array Domain := #[]
  let mut rid : Std.TreeMap String Nat := {}
  let mut cid : Std.TreeMap String Nat := {}
  let mut marked := false
  let mut lows : Std.TreeSet Nat := {}
  let mut highs : Std.TreeSet Nat := {}
  let mut seen : Std.TreeSet (Nat × Nat) := {}
  let mut dataset : Option String := none
  for line in text.toList.splitOn '\n' do
    let tok := fields line
    if tok.isEmpty || tok.head!.startsWith "*" then continue
    guard (phase != 7)
    let key := tok.head!
    let args := tok.tail!
    if phase == 0 && key == "NAME" then
      guard (!named && (args.length ≤ 1 || (args.length == 2 && args[1]! == "FREE")))
      named := true
    else if phase == 0 && key == "OBJSENSE" then
      guard sense.isNone
      if args.isEmpty then phase := 8
      else
        guard (args.length == 1)
        sense := some (← dir args.head!)
    else if phase == 8 then
      guard args.isEmpty
      sense := some (← dir key)
      phase := 0
    else if phase == 0 && key == "OBJNAME" then
      guard obj.isNone
      if args.isEmpty then phase := 9
      else
        guard (args.length == 1)
        obj := some args.head!
    else if phase == 9 then
      guard args.isEmpty
      obj := some key
      phase := 0
    else if args.isEmpty then
      guard (!marked)
      dataset := none
      match key with
      | "ROWS" => guard (phase == 0); phase := 1
      | "COLUMNS" => guard (phase == 1 && first.isSome); phase := 2
      | "RHS" => guard (phase == 2); phase := 3
      | "RANGES" => guard (phase ≥ 2 && phase < 4); phase := 4
      | "BOUNDS" => guard (phase ≥ 2 && phase < 5); phase := 5
      | "ENDATA" => guard (phase ≥ 2 && phase ≤ 5); phase := 7
      | _ => return ← none
    else if phase == 1 then
      guard (["N","L","E","G"].contains key && args.length == 1)
      let name := args.head!
      guard (!rid.contains name)
      if key == "N" && first.isNone then first := some name
      rid := rid.insert name rs.size
      rs := rs.push {name,kind := key}
    else if phase == 2 then
      if args.head! == "'MARKER'" || args.head! == "MARKER" then
        guard (args.length == 2)
        let m := args[1]!
        if m == "'INTORG'" || m == "INTORG" then
          guard (!marked)
          marked := true
        else
          guard (marked && (m == "'INTEND'" || m == "INTEND"))
          marked := false
        continue
      let j := cid.getD key cs.size
      if j == cs.size then
        cid := cid.insert key j
        cs := cs.push {name := key, integral := marked}
      else guard (cs[j]!.integral == marked)
      for (r,v) in ← pairs args do
        let i ← rid[r]?
        guard (!seen.contains (i,j))
        seen := seen.insert (i,j)
        let a ← decimal v
        if a != 0 then rs := rs.modify i fun row => { row with terms := row.terms.push (j,a) }
    else if phase == 3 || phase == 4 then
      dataset ← setName dataset key
      for (r,v) in ← pairs args do
        let i ← rid[r]?
        let a ← decimal v
        if phase == 3 then
          guard rs[i]!.rhs.isNone
          rs := rs.modify i fun row => { row with rhs := some a }
        else
          guard (rs[i]!.span.isNone && rs[i]!.kind != "N")
          rs := rs.modify i fun row => { row with span := some a }
    else if phase == 5 then
      dataset ← setName dataset args.head!
      guard (args.length ≥ 2)
      let j ← cid[args[1]!]?
      let mut c := cs[j]!
      let hasValue := ["LO","UP","LI","UI","FX"].contains key
      guard (args.length == (if hasValue then 3 else 2))
      let a ← if hasValue then decimal args[2]! else some 0
      if ["LO","LI","MI","FR","FX","BV"].contains key then
        guard (!lows.contains j)
        lows := lows.insert j
      if ["UP","UI","PL","FR","FX","BV"].contains key then
        guard (!highs.contains j)
        highs := highs.insert j
      if ["BV","LI","UI"].contains key then c := {c with integral := true}
      match key with
      | "LO" | "LI" => c := { c with lo := some a }
      | "UP" | "UI" => c := { c with hi := some a }
      | "MI" => c := {c with lo := none}
      | "PL" => c := {c with hi := none}
      | "FR" => c := {c with lo := none, hi := none}
      | "FX" => c := {c with lo := some a, hi := some a}
      | "BV" => c := {c with lo := some 0, hi := some 1}
      | _ => return ← none
      cs := cs.set! j c
    else return ← none
  guard (phase == 7)
  let name ← obj.orElse (fun _ => first)
  let k ← rid[name]?
  let o := rs[k]!
  guard (o.kind == "N")
  for j in [:cs.size] do
    let c := cs[j]!
    if !lows.contains j then
      if c.hi.any (fun h => h < 0) then cs := cs.set! j {c with lo := none}
      else if c.integral && !highs.contains j then cs := cs.set! j {c with hi := some 1}
  let mut rows := #[]
  for r in rs do
    if r.kind != "N" then
      let (lo,hi) := bounds r
      rows := rows.push (Row.mk r.name r.terms lo hi)
  return ⟨sense.getD false,cs,rows,o.terms,-(o.rhs.getD 0)⟩

end Rift
