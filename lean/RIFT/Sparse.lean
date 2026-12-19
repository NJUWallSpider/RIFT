module

@[expose] public section
namespace RIFT

/-- Original name, integrality, lower bound, upper bound and objective coefficient. -/
abbrev Column := String × Bool × Option Rat × Option Rat × Rat

/-- Original column name and nonzero coefficient. -/
abbrev Entry := String × Rat

/-- Original name, relation ("E", "L" or "G"), right-hand side and nonzeros. -/
abbrev Row := String × String × Rat × List Entry

/-- The objective (minimize, offset), columns and rows of an MPS model. -/
abbrev Sparse := (Bool × Rat) × List Column × List Row

end RIFT
