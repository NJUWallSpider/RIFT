-- disproved
set_option maxRecDepth 2048 in
by
  have shape : Rift.PrimalWitness.shapeOK Rift.Target.witnessData Rift.Target.model.columns.length = true := by
    change Rift.PrimalWitness.shapeOK Rift.Target.witnessData Rift.PackedData.columnBlocks.flatten.length = true
    rw [Rift.PrimalWitness.flatten_length]
    decide +kernel
  have columns : Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 0 Rift.Target.model.columns = true := by
    obtain ⟨c0, length0, c1, length1, c2, length2, c3, length3, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 0 Rift.PackedData.cols0 = true ∧
        0 + Rift.PackedData.cols0.length = 128 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 128 Rift.PackedData.cols1 = true ∧
        128 + Rift.PackedData.cols1.length = 256 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 256 Rift.PackedData.cols2 = true ∧
        256 + Rift.PackedData.cols2.length = 384 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 384 Rift.PackedData.cols3 = true ∧
        384 + Rift.PackedData.cols3.length = 512 ∧
      True := by decide +kernel
    obtain ⟨c4, length4, c5, length5, c6, length6, c7, length7, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 512 Rift.PackedData.cols4 = true ∧
        512 + Rift.PackedData.cols4.length = 640 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 640 Rift.PackedData.cols5 = true ∧
        640 + Rift.PackedData.cols5.length = 768 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 768 Rift.PackedData.cols6 = true ∧
        768 + Rift.PackedData.cols6.length = 896 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 896 Rift.PackedData.cols7 = true ∧
        896 + Rift.PackedData.cols7.length = 1024 ∧
      True := by decide +kernel
    obtain ⟨c8, length8, c9, length9, c10, length10, c11, length11, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1024 Rift.PackedData.cols8 = true ∧
        1024 + Rift.PackedData.cols8.length = 1152 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1152 Rift.PackedData.cols9 = true ∧
        1152 + Rift.PackedData.cols9.length = 1280 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1280 Rift.PackedData.cols10 = true ∧
        1280 + Rift.PackedData.cols10.length = 1408 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1408 Rift.PackedData.cols11 = true ∧
        1408 + Rift.PackedData.cols11.length = 1536 ∧
      True := by decide +kernel
    obtain ⟨c12, length12, c13, length13, c14, length14, c15, length15, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1536 Rift.PackedData.cols12 = true ∧
        1536 + Rift.PackedData.cols12.length = 1664 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1664 Rift.PackedData.cols13 = true ∧
        1664 + Rift.PackedData.cols13.length = 1792 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1792 Rift.PackedData.cols14 = true ∧
        1792 + Rift.PackedData.cols14.length = 1920 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 1920 Rift.PackedData.cols15 = true ∧
        1920 + Rift.PackedData.cols15.length = 2048 ∧
      True := by decide +kernel
    obtain ⟨c16, length16, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2048 Rift.PackedData.cols16 = true ∧
        2048 + Rift.PackedData.cols16.length = 2051 ∧
      True := by decide +kernel
    have ct17 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2051 Rift.PackedData.columnTail17 = true := by rfl
    have ct16 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2048 Rift.PackedData.columnTail16 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2048 2051 Rift.PackedData.cols16
        (rest := Rift.PackedData.columnTail17) length16 c16 ct17
    have ct15 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1920 Rift.PackedData.columnTail15 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1920 2048 Rift.PackedData.cols15
        (rest := Rift.PackedData.columnTail16) length15 c15 ct16
    have ct14 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1792 Rift.PackedData.columnTail14 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1792 1920 Rift.PackedData.cols14
        (rest := Rift.PackedData.columnTail15) length14 c14 ct15
    have ct13 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1664 Rift.PackedData.columnTail13 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1664 1792 Rift.PackedData.cols13
        (rest := Rift.PackedData.columnTail14) length13 c13 ct14
    have ct12 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1536 Rift.PackedData.columnTail12 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1536 1664 Rift.PackedData.cols12
        (rest := Rift.PackedData.columnTail13) length12 c12 ct13
    have ct11 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1408 Rift.PackedData.columnTail11 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1408 1536 Rift.PackedData.cols11
        (rest := Rift.PackedData.columnTail12) length11 c11 ct12
    have ct10 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1280 Rift.PackedData.columnTail10 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1280 1408 Rift.PackedData.cols10
        (rest := Rift.PackedData.columnTail11) length10 c10 ct11
    have ct9 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1152 Rift.PackedData.columnTail9 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1152 1280 Rift.PackedData.cols9
        (rest := Rift.PackedData.columnTail10) length9 c9 ct10
    have ct8 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 1024 Rift.PackedData.columnTail8 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 1024 1152 Rift.PackedData.cols8
        (rest := Rift.PackedData.columnTail9) length8 c8 ct9
    have ct7 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 896 Rift.PackedData.columnTail7 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 896 1024 Rift.PackedData.cols7
        (rest := Rift.PackedData.columnTail8) length7 c7 ct8
    have ct6 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 768 Rift.PackedData.columnTail6 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 768 896 Rift.PackedData.cols6
        (rest := Rift.PackedData.columnTail7) length6 c6 ct7
    have ct5 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 640 Rift.PackedData.columnTail5 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 640 768 Rift.PackedData.cols5
        (rest := Rift.PackedData.columnTail6) length5 c5 ct6
    have ct4 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 512 Rift.PackedData.columnTail4 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 512 640 Rift.PackedData.cols4
        (rest := Rift.PackedData.columnTail5) length4 c4 ct5
    have ct3 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 384 Rift.PackedData.columnTail3 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 384 512 Rift.PackedData.cols3
        (rest := Rift.PackedData.columnTail4) length3 c3 ct4
    have ct2 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 256 Rift.PackedData.columnTail2 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 256 384 Rift.PackedData.cols2
        (rest := Rift.PackedData.columnTail3) length2 c2 ct3
    have ct1 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 128 Rift.PackedData.columnTail1 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 128 256 Rift.PackedData.cols1
        (rest := Rift.PackedData.columnTail2) length1 c1 ct2
    have ct0 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 0 Rift.PackedData.columnTail0 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 0 128 Rift.PackedData.cols0
        (rest := Rift.PackedData.columnTail1) length0 c0 ct1
    change Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 0 Rift.PackedData.columnBlocks.flatten = true
    rw [Rift.PrimalWitness.checkColumnsBlocks_flatten]
    exact ct0
  have rows : Rift.Target.model.rows.all (Rift.PrimalWitness.rowOK Rift.Target.witnessData) = true := by
    have rt1 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail1 = true := by rfl
    have rt0 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail0 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows0
        (rest := Rift.PackedData.rowTail1)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow0 Rift.PackedData.entries0 rfl (by decide +kernel)) rt1
    change Rift.PackedData.rowBlocks.flatten.all (Rift.PrimalWitness.rowOK Rift.Target.witnessData) = true
    rw [Rift.PrimalWitness.checkRowsBlocks_flatten]
    exact rt0

  exact Rift.PrimalWitness.disproves_sound_of_parts Rift.Target.model Rift.Target.witnessData Rift.Target.witnessObjective Rift.Target.bound shape columns rows (by decide +kernel) (by decide +kernel)
