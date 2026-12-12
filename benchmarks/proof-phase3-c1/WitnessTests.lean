import RIFTProof.Witness

open Rift

namespace WitnessTests

def integerCol : Variable := ⟨some 0, some 2, true⟩
def realCol : Variable := ⟨some 0, some 1, false⟩
def fixture : Mip :=
  ⟨[integerCol, realCol], [⟨some 1, some 2, [(0, 1), (1, 1)]⟩],
    [(0, 1), (1, 2)], 1 / 3, .minimize⟩
def valid : PrimalWitness := ⟨2, #[#[1, 1 / 2]], none⟩
def acrossChunk : PrimalWitness := ⟨129, #[Array.replicate 128 (-2 : ℚ), #[3 / 7]], none⟩

example : valid.get 0 = 1 := by decide +kernel
example : valid.get 1 = 1 / 2 := by decide +kernel
example : acrossChunk.shapeOK 129 = true := by decide +kernel
example : acrossChunk.get 127 = -2 := by decide +kernel
example : acrossChunk.get 128 = 3 / 7 := by decide +kernel
example : PrimalWitness.check fixture valid (7 / 3) = true := by decide +kernel
example : PrimalWitness.check fixture valid 2 = false := by decide +kernel
example : PrimalWitness.check fixture ⟨1, #[#[1]], none⟩ (7 / 3) = false := by decide +kernel
example : PrimalWitness.check fixture ⟨2, #[#[1], #[1 / 2]], none⟩ (7 / 3) = false := by decide +kernel
example : PrimalWitness.check fixture ⟨2, #[#[1, 1 / 2, 0]], none⟩ (7 / 3) = false := by decide +kernel
example : PrimalWitness.columnOK integerCol (-1) = false := by decide +kernel
example : PrimalWitness.columnOK integerCol 3 = false := by decide +kernel
example : PrimalWitness.columnOK integerCol (1 / 2) = false := by decide +kernel
example : PrimalWitness.columnOK realCol (1 / 2) = true := by decide +kernel
example : valid.rowOK ⟨some 2, none, [(0, 1), (1, 1)]⟩ = false := by decide +kernel
example : valid.rowOK ⟨none, some 1, [(0, 1), (1, 1)]⟩ = false := by decide +kernel
example : valid.rowOK ⟨none, some 100, [(2, 1)]⟩ = false := by decide +kernel
example : PrimalWitness.check {fixture with objective := [(2, 1)]} valid (1 / 3) = false := by decide +kernel
example : PrimalWitness.check {fixture with sense := .maximize} valid (-7 / 3) = true := by decide +kernel
example : PrimalWitness.check {fixture with sense := .maximize} valid (7 / 3) = false := by decide +kernel
example : PrimalWitness.disproves fixture valid (7 / 3) 3 = true := by decide +kernel
example : PrimalWitness.disproves fixture valid (7 / 3) (7 / 3) = false := by decide +kernel
example : PrimalWitness.disproves fixture valid (7 / 3) 2 = false := by decide +kernel
example : valid.checkColumnsBlocks 0 [[integerCol], [realCol]] = true := by decide +kernel
example : valid.checkColumnsBlocks 0 [[realCol], [integerCol]] = false := by decide +kernel
example : valid.checkRowEntryBlocks (some 1) (some 2) [[(0, 1)], [(1, 1)]] = true := by
  decide +kernel
example : valid.checkRowEntryBlocks (some 2) none [[(0, 1)], [(1, 1)]] = false := by
  decide +kernel
example : valid.checkRowEntryBlocks none (some 100) [[(2, 1)]] = false := by decide +kernel

example : ∃ x, fixture.Feasible x ∧ fixture.CanonicalObjective x = (7 / 3 : ℝ) := by
  simpa using PrimalWitness.check_sound fixture valid (7 / 3) (by decide +kernel)

example : ∃ x, fixture.Feasible x ∧ fixture.CanonicalObjective x < (3 : ℝ) := by
  simpa using PrimalWitness.disproves_sound fixture valid (7 / 3) 3 (by decide +kernel)

def columnsByBlock := [[integerCol], [realCol]]
def blockFixture : Mip := {fixture with columns := columnsByBlock.flatten}

example : ∃ x, blockFixture.Feasible x ∧ blockFixture.CanonicalObjective x = (7 / 3 : ℝ) := by
  have shape : valid.shapeOK blockFixture.columns.length = true := by
    change valid.shapeOK columnsByBlock.flatten.length = true
    rw [PrimalWitness.flatten_length]
    decide +kernel
  have columns : valid.checkColumnsFrom 0 blockFixture.columns = true := by
    change valid.checkColumnsFrom 0 columnsByBlock.flatten = true
    rw [PrimalWitness.checkColumnsBlocks_flatten]
    decide +kernel
  simpa using PrimalWitness.check_sound_of_parts blockFixture valid (7 / 3)
    shape columns (by decide +kernel) (by decide +kernel)

def sparseValues : SparsePointTree := .branch 1 (1 / 2) (.branch 0 1 .empty .empty) .empty
def sparseValid : PrimalWitness := ⟨2, #[], some (0x3, sparseValues)⟩
def sparseWrongOrder : PrimalWitness :=
  ⟨2, #[], some (0x3, .branch 0 1 (.branch 1 (1 / 2) .empty .empty) .empty)⟩
def sparseWrongMap : PrimalWitness := ⟨2, #[], some (0x7, sparseValues)⟩

example : sparseValid.shapeOK 2 = true := by decide +kernel
example : sparseValid.get 0 = 1 := by decide +kernel
example : sparseValid.get 1 = 1 / 2 := by decide +kernel
example : sparseValid.get 2 = 0 := by decide +kernel
example : PrimalWitness.check fixture sparseValid (7 / 3) = true := by decide +kernel
example : PrimalWitness.disproves fixture sparseValid (7 / 3) 3 = true := by decide +kernel
example : sparseWrongOrder.shapeOK 2 = false := by decide +kernel
example : sparseWrongMap.shapeOK 2 = false := by decide +kernel
example : PrimalWitness.shapeOK ⟨2, #[], some (0x1, sparseValues)⟩ 2 = false := by
  decide +kernel
example : PrimalWitness.shapeOK ⟨1, #[], some (0x3, sparseValues)⟩ 1 = false := by
  decide +kernel
example : PrimalWitness.shapeOK ⟨2, #[#[0, 0]], some (0x3, sparseValues)⟩ 2 = false := by
  decide +kernel

#print axioms PrimalWitness.check_sound
#print axioms PrimalWitness.disproves_sound
#print axioms PrimalWitness.checkColumnsBlocks_flatten
#print axioms PrimalWitness.checkRowsBlocks_flatten
#print axioms PrimalWitness.checkRowEntryBlocks_flatten

end WitnessTests
