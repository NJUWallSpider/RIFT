import RiftMPS
open Rift

example : decimal "-12.30D-2" = some (-123 / 1000) := by decide +kernel
example : decimal "1e" = none := by decide +kernel
example : decimal "1.1.1" = none := by decide +kernel

def sample := "NAME R FREE\nOBJSENSE\n MAX\nOBJNAME obj\nROWS\n N skip\n N obj\n E e\n L l\n G g\nCOLUMNS\n k 'MARKER' 'INTORG'\n x obj 1.5D+1 e 1\n y l 1\n q 'MARKER' 'INTEND'\n z g 2\nRHS\n b obj 3.5 e 7\n b l 4 g 1\nRANGES\n v e -2 l 3\n v g -2\nBOUNDS\n LI a y 2\n UP a z -1\nENDATA\n"

example : parseMPS sample = some
    ⟨true, #[⟨"x",true,some 0,some 1⟩, ⟨"y",true,some 2,none⟩,
              ⟨"z",false,none,some (-1)⟩],
      #[⟨"e", #[(0,1)], some 5, some 7⟩, ⟨"l", #[(1,1)], some 1, some 4⟩,
        ⟨"g", #[(2,2)], some 1, some 3⟩], #[(0,15)], -7/2⟩ := by native_decide

def preamble := "ROWS\n N o\n L r\nCOLUMNS\n x o 1 r 2\n"
example : ([" x o 1", " y unknown 1", " y r nan", "RHS\n a r 1\n b r 2", "RHS\n v r 1 r 1",
    "QCMATRIX r", "BOUNDS\n SC a x 1", " m 'MARKER' 'INTORG'"].all fun s =>
      (parseMPS (preamble ++ s ++ "\nENDATA")).isNone) = true := by native_decide
example : parseMPS preamble = none := by native_decide
example : parseMPS (sample ++ "garbage") = none := by native_decide
