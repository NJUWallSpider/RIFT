import RIFT

open RIFT
namespace CP

abbrev Key := Fin 4

def build (s : IndexSpace Key) (cost : Affine Key) (cs : Array (NamedConstraint Key)) :
    Model Key where
  index := s
  column i := ⟨s!"v{i.val}", match i.val with
    | 0 | 1 => .binary
    | 2 => .finiteInt #[(0,0), (2,3)]
    | _ => .integer (.finite 0) (.finite 4)⟩
  objective := ⟨.min, cost⟩
  groups := #[Family.on (.fin cs.size) fun i => cs[i]]

def yes : Literal Key := ⟨0, true⟩
def no : Literal Key := ⟨1, true⟩
def notB : Literal Key := ⟨1, false⟩

def t0 : Interval Key := ⟨.const 0, .const 2, .var 2, none⟩
def t1 : Interval Key := ⟨.var 2, .const 1, .var 3, some yes⟩
def absent : Interval Key := ⟨.const 1, .const 3, .const 1, some no⟩
def point : Interval Key := ⟨.const 1, .const 0, .const 1, none⟩

def rows : Array (NamedConstraint Key) := #[
  ⟨"or", .boolOr #[yes, no]⟩,
  ⟨"and", .boolAnd #[yes, notB]⟩,
  ⟨"xor", .boolXor #[yes, no]⟩,
  ⟨"one", .exactlyOne #[yes, no]⟩,
  ⟨"atMost", .atMostOne #[yes, no]⟩,
  ⟨"when", .enforced yes (.ge (.var 2) (.const 2))⟩,
  ⟨"unless", .enforced no (.eq (.var 2) (.const 0))⟩,
  ⟨"distinct", .allDifferent #[.var 0, .var 1, .var 2, .var 3]⟩,
  ⟨"select", .element (.var 0) #[.const 9, .var 2] (.const 2)⟩,
  ⟨"pairs", .table #[.var 2, .var 3] #[#[2,3], #[3,4]]⟩,
  ⟨"present", .interval t0⟩, ⟨"optional", .interval absent⟩,
  ⟨"sequence", .noOverlap #[t0, t1, absent]⟩,
  ⟨"boxes", .noOverlap2D #[t0, t1] #[t0, t0]⟩,
  ⟨"load", .cumulative #[t0, t1, point, absent] #[.const 1, .const 1, .const 9, .const 5] (.const 1)⟩,
  ⟨"tour", .circuit #[(0,1,yes), (1,0,yes), (0,0,no), (1,1,no)]⟩,
  ⟨"path", .automaton #[.var 2, .var 3] 0 #[2] #[(0,2,1), (1,3,2)]⟩]

def schedule := build (.fin 4) (.var 2 + .var 3) rows

end CP
