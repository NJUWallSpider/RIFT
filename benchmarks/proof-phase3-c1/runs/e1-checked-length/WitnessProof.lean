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
    obtain ⟨c16, length16, c17, length17, c18, length18, c19, length19, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2048 Rift.PackedData.cols16 = true ∧
        2048 + Rift.PackedData.cols16.length = 2176 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2176 Rift.PackedData.cols17 = true ∧
        2176 + Rift.PackedData.cols17.length = 2304 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2304 Rift.PackedData.cols18 = true ∧
        2304 + Rift.PackedData.cols18.length = 2432 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2432 Rift.PackedData.cols19 = true ∧
        2432 + Rift.PackedData.cols19.length = 2560 ∧
      True := by decide +kernel
    obtain ⟨c20, length20, c21, length21, c22, length22, c23, length23, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2560 Rift.PackedData.cols20 = true ∧
        2560 + Rift.PackedData.cols20.length = 2688 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2688 Rift.PackedData.cols21 = true ∧
        2688 + Rift.PackedData.cols21.length = 2816 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2816 Rift.PackedData.cols22 = true ∧
        2816 + Rift.PackedData.cols22.length = 2944 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 2944 Rift.PackedData.cols23 = true ∧
        2944 + Rift.PackedData.cols23.length = 3072 ∧
      True := by decide +kernel
    obtain ⟨c24, length24, c25, length25, c26, length26, c27, length27, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3072 Rift.PackedData.cols24 = true ∧
        3072 + Rift.PackedData.cols24.length = 3200 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3200 Rift.PackedData.cols25 = true ∧
        3200 + Rift.PackedData.cols25.length = 3328 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3328 Rift.PackedData.cols26 = true ∧
        3328 + Rift.PackedData.cols26.length = 3456 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3456 Rift.PackedData.cols27 = true ∧
        3456 + Rift.PackedData.cols27.length = 3584 ∧
      True := by decide +kernel
    obtain ⟨c28, length28, c29, length29, c30, length30, c31, length31, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3584 Rift.PackedData.cols28 = true ∧
        3584 + Rift.PackedData.cols28.length = 3712 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3712 Rift.PackedData.cols29 = true ∧
        3712 + Rift.PackedData.cols29.length = 3840 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3840 Rift.PackedData.cols30 = true ∧
        3840 + Rift.PackedData.cols30.length = 3968 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 3968 Rift.PackedData.cols31 = true ∧
        3968 + Rift.PackedData.cols31.length = 4096 ∧
      True := by decide +kernel
    obtain ⟨c32, length32, c33, length33, c34, length34, c35, length35, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4096 Rift.PackedData.cols32 = true ∧
        4096 + Rift.PackedData.cols32.length = 4224 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4224 Rift.PackedData.cols33 = true ∧
        4224 + Rift.PackedData.cols33.length = 4352 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4352 Rift.PackedData.cols34 = true ∧
        4352 + Rift.PackedData.cols34.length = 4480 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4480 Rift.PackedData.cols35 = true ∧
        4480 + Rift.PackedData.cols35.length = 4608 ∧
      True := by decide +kernel
    obtain ⟨c36, length36, c37, length37, c38, length38, c39, length39, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4608 Rift.PackedData.cols36 = true ∧
        4608 + Rift.PackedData.cols36.length = 4736 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4736 Rift.PackedData.cols37 = true ∧
        4736 + Rift.PackedData.cols37.length = 4864 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4864 Rift.PackedData.cols38 = true ∧
        4864 + Rift.PackedData.cols38.length = 4992 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 4992 Rift.PackedData.cols39 = true ∧
        4992 + Rift.PackedData.cols39.length = 5120 ∧
      True := by decide +kernel
    obtain ⟨c40, length40, c41, length41, c42, length42, c43, length43, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 5120 Rift.PackedData.cols40 = true ∧
        5120 + Rift.PackedData.cols40.length = 5248 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 5248 Rift.PackedData.cols41 = true ∧
        5248 + Rift.PackedData.cols41.length = 5376 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 5376 Rift.PackedData.cols42 = true ∧
        5376 + Rift.PackedData.cols42.length = 5504 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 5504 Rift.PackedData.cols43 = true ∧
        5504 + Rift.PackedData.cols43.length = 5632 ∧
      True := by decide +kernel
    obtain ⟨c44, length44, c45, length45, c46, length46, c47, length47, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 5632 Rift.PackedData.cols44 = true ∧
        5632 + Rift.PackedData.cols44.length = 5760 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 5760 Rift.PackedData.cols45 = true ∧
        5760 + Rift.PackedData.cols45.length = 5888 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 5888 Rift.PackedData.cols46 = true ∧
        5888 + Rift.PackedData.cols46.length = 6016 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6016 Rift.PackedData.cols47 = true ∧
        6016 + Rift.PackedData.cols47.length = 6144 ∧
      True := by decide +kernel
    obtain ⟨c48, length48, c49, length49, c50, length50, c51, length51, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6144 Rift.PackedData.cols48 = true ∧
        6144 + Rift.PackedData.cols48.length = 6272 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6272 Rift.PackedData.cols49 = true ∧
        6272 + Rift.PackedData.cols49.length = 6400 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6400 Rift.PackedData.cols50 = true ∧
        6400 + Rift.PackedData.cols50.length = 6528 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6528 Rift.PackedData.cols51 = true ∧
        6528 + Rift.PackedData.cols51.length = 6656 ∧
      True := by decide +kernel
    obtain ⟨c52, length52, c53, length53, c54, length54, c55, length55, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6656 Rift.PackedData.cols52 = true ∧
        6656 + Rift.PackedData.cols52.length = 6784 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6784 Rift.PackedData.cols53 = true ∧
        6784 + Rift.PackedData.cols53.length = 6912 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 6912 Rift.PackedData.cols54 = true ∧
        6912 + Rift.PackedData.cols54.length = 7040 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7040 Rift.PackedData.cols55 = true ∧
        7040 + Rift.PackedData.cols55.length = 7168 ∧
      True := by decide +kernel
    obtain ⟨c56, length56, c57, length57, c58, length58, c59, length59, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7168 Rift.PackedData.cols56 = true ∧
        7168 + Rift.PackedData.cols56.length = 7296 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7296 Rift.PackedData.cols57 = true ∧
        7296 + Rift.PackedData.cols57.length = 7424 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7424 Rift.PackedData.cols58 = true ∧
        7424 + Rift.PackedData.cols58.length = 7552 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7552 Rift.PackedData.cols59 = true ∧
        7552 + Rift.PackedData.cols59.length = 7680 ∧
      True := by decide +kernel
    obtain ⟨c60, length60, c61, length61, c62, length62, c63, length63, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7680 Rift.PackedData.cols60 = true ∧
        7680 + Rift.PackedData.cols60.length = 7808 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7808 Rift.PackedData.cols61 = true ∧
        7808 + Rift.PackedData.cols61.length = 7936 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 7936 Rift.PackedData.cols62 = true ∧
        7936 + Rift.PackedData.cols62.length = 8064 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8064 Rift.PackedData.cols63 = true ∧
        8064 + Rift.PackedData.cols63.length = 8192 ∧
      True := by decide +kernel
    obtain ⟨c64, length64, c65, length65, c66, length66, c67, length67, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8192 Rift.PackedData.cols64 = true ∧
        8192 + Rift.PackedData.cols64.length = 8320 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8320 Rift.PackedData.cols65 = true ∧
        8320 + Rift.PackedData.cols65.length = 8448 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8448 Rift.PackedData.cols66 = true ∧
        8448 + Rift.PackedData.cols66.length = 8576 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8576 Rift.PackedData.cols67 = true ∧
        8576 + Rift.PackedData.cols67.length = 8704 ∧
      True := by decide +kernel
    obtain ⟨c68, length68, c69, length69, c70, length70, c71, length71, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8704 Rift.PackedData.cols68 = true ∧
        8704 + Rift.PackedData.cols68.length = 8832 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8832 Rift.PackedData.cols69 = true ∧
        8832 + Rift.PackedData.cols69.length = 8960 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 8960 Rift.PackedData.cols70 = true ∧
        8960 + Rift.PackedData.cols70.length = 9088 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9088 Rift.PackedData.cols71 = true ∧
        9088 + Rift.PackedData.cols71.length = 9216 ∧
      True := by decide +kernel
    obtain ⟨c72, length72, c73, length73, c74, length74, c75, length75, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9216 Rift.PackedData.cols72 = true ∧
        9216 + Rift.PackedData.cols72.length = 9344 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9344 Rift.PackedData.cols73 = true ∧
        9344 + Rift.PackedData.cols73.length = 9472 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9472 Rift.PackedData.cols74 = true ∧
        9472 + Rift.PackedData.cols74.length = 9600 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9600 Rift.PackedData.cols75 = true ∧
        9600 + Rift.PackedData.cols75.length = 9728 ∧
      True := by decide +kernel
    obtain ⟨c76, length76, c77, length77, c78, length78, c79, length79, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9728 Rift.PackedData.cols76 = true ∧
        9728 + Rift.PackedData.cols76.length = 9856 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9856 Rift.PackedData.cols77 = true ∧
        9856 + Rift.PackedData.cols77.length = 9984 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 9984 Rift.PackedData.cols78 = true ∧
        9984 + Rift.PackedData.cols78.length = 10112 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 10112 Rift.PackedData.cols79 = true ∧
        10112 + Rift.PackedData.cols79.length = 10240 ∧
      True := by decide +kernel
    obtain ⟨c80, length80, c81, length81, c82, length82, c83, length83, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 10240 Rift.PackedData.cols80 = true ∧
        10240 + Rift.PackedData.cols80.length = 10368 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 10368 Rift.PackedData.cols81 = true ∧
        10368 + Rift.PackedData.cols81.length = 10496 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 10496 Rift.PackedData.cols82 = true ∧
        10496 + Rift.PackedData.cols82.length = 10624 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 10624 Rift.PackedData.cols83 = true ∧
        10624 + Rift.PackedData.cols83.length = 10752 ∧
      True := by decide +kernel
    obtain ⟨c84, length84, c85, length85, c86, length86, _⟩ :
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 10752 Rift.PackedData.cols84 = true ∧
        10752 + Rift.PackedData.cols84.length = 10880 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 10880 Rift.PackedData.cols85 = true ∧
        10880 + Rift.PackedData.cols85.length = 11008 ∧
      Rift.PrimalWitness.checkColumnsFrom Rift.Target.witnessData 11008 Rift.PackedData.cols86 = true ∧
        11008 + Rift.PackedData.cols86.length = 11100 ∧
      True := by decide +kernel
    have ct87 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 11100 Rift.PackedData.columnTail87 = true := by rfl
    have ct86 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 11008 Rift.PackedData.columnTail86 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 11008 11100 Rift.PackedData.cols86
        (rest := Rift.PackedData.columnTail87) length86 c86 ct87
    have ct85 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 10880 Rift.PackedData.columnTail85 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 10880 11008 Rift.PackedData.cols85
        (rest := Rift.PackedData.columnTail86) length85 c85 ct86
    have ct84 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 10752 Rift.PackedData.columnTail84 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 10752 10880 Rift.PackedData.cols84
        (rest := Rift.PackedData.columnTail85) length84 c84 ct85
    have ct83 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 10624 Rift.PackedData.columnTail83 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 10624 10752 Rift.PackedData.cols83
        (rest := Rift.PackedData.columnTail84) length83 c83 ct84
    have ct82 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 10496 Rift.PackedData.columnTail82 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 10496 10624 Rift.PackedData.cols82
        (rest := Rift.PackedData.columnTail83) length82 c82 ct83
    have ct81 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 10368 Rift.PackedData.columnTail81 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 10368 10496 Rift.PackedData.cols81
        (rest := Rift.PackedData.columnTail82) length81 c81 ct82
    have ct80 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 10240 Rift.PackedData.columnTail80 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 10240 10368 Rift.PackedData.cols80
        (rest := Rift.PackedData.columnTail81) length80 c80 ct81
    have ct79 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 10112 Rift.PackedData.columnTail79 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 10112 10240 Rift.PackedData.cols79
        (rest := Rift.PackedData.columnTail80) length79 c79 ct80
    have ct78 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9984 Rift.PackedData.columnTail78 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9984 10112 Rift.PackedData.cols78
        (rest := Rift.PackedData.columnTail79) length78 c78 ct79
    have ct77 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9856 Rift.PackedData.columnTail77 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9856 9984 Rift.PackedData.cols77
        (rest := Rift.PackedData.columnTail78) length77 c77 ct78
    have ct76 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9728 Rift.PackedData.columnTail76 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9728 9856 Rift.PackedData.cols76
        (rest := Rift.PackedData.columnTail77) length76 c76 ct77
    have ct75 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9600 Rift.PackedData.columnTail75 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9600 9728 Rift.PackedData.cols75
        (rest := Rift.PackedData.columnTail76) length75 c75 ct76
    have ct74 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9472 Rift.PackedData.columnTail74 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9472 9600 Rift.PackedData.cols74
        (rest := Rift.PackedData.columnTail75) length74 c74 ct75
    have ct73 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9344 Rift.PackedData.columnTail73 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9344 9472 Rift.PackedData.cols73
        (rest := Rift.PackedData.columnTail74) length73 c73 ct74
    have ct72 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9216 Rift.PackedData.columnTail72 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9216 9344 Rift.PackedData.cols72
        (rest := Rift.PackedData.columnTail73) length72 c72 ct73
    have ct71 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 9088 Rift.PackedData.columnTail71 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 9088 9216 Rift.PackedData.cols71
        (rest := Rift.PackedData.columnTail72) length71 c71 ct72
    have ct70 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8960 Rift.PackedData.columnTail70 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8960 9088 Rift.PackedData.cols70
        (rest := Rift.PackedData.columnTail71) length70 c70 ct71
    have ct69 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8832 Rift.PackedData.columnTail69 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8832 8960 Rift.PackedData.cols69
        (rest := Rift.PackedData.columnTail70) length69 c69 ct70
    have ct68 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8704 Rift.PackedData.columnTail68 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8704 8832 Rift.PackedData.cols68
        (rest := Rift.PackedData.columnTail69) length68 c68 ct69
    have ct67 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8576 Rift.PackedData.columnTail67 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8576 8704 Rift.PackedData.cols67
        (rest := Rift.PackedData.columnTail68) length67 c67 ct68
    have ct66 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8448 Rift.PackedData.columnTail66 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8448 8576 Rift.PackedData.cols66
        (rest := Rift.PackedData.columnTail67) length66 c66 ct67
    have ct65 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8320 Rift.PackedData.columnTail65 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8320 8448 Rift.PackedData.cols65
        (rest := Rift.PackedData.columnTail66) length65 c65 ct66
    have ct64 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8192 Rift.PackedData.columnTail64 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8192 8320 Rift.PackedData.cols64
        (rest := Rift.PackedData.columnTail65) length64 c64 ct65
    have ct63 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 8064 Rift.PackedData.columnTail63 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 8064 8192 Rift.PackedData.cols63
        (rest := Rift.PackedData.columnTail64) length63 c63 ct64
    have ct62 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7936 Rift.PackedData.columnTail62 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7936 8064 Rift.PackedData.cols62
        (rest := Rift.PackedData.columnTail63) length62 c62 ct63
    have ct61 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7808 Rift.PackedData.columnTail61 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7808 7936 Rift.PackedData.cols61
        (rest := Rift.PackedData.columnTail62) length61 c61 ct62
    have ct60 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7680 Rift.PackedData.columnTail60 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7680 7808 Rift.PackedData.cols60
        (rest := Rift.PackedData.columnTail61) length60 c60 ct61
    have ct59 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7552 Rift.PackedData.columnTail59 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7552 7680 Rift.PackedData.cols59
        (rest := Rift.PackedData.columnTail60) length59 c59 ct60
    have ct58 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7424 Rift.PackedData.columnTail58 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7424 7552 Rift.PackedData.cols58
        (rest := Rift.PackedData.columnTail59) length58 c58 ct59
    have ct57 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7296 Rift.PackedData.columnTail57 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7296 7424 Rift.PackedData.cols57
        (rest := Rift.PackedData.columnTail58) length57 c57 ct58
    have ct56 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7168 Rift.PackedData.columnTail56 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7168 7296 Rift.PackedData.cols56
        (rest := Rift.PackedData.columnTail57) length56 c56 ct57
    have ct55 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 7040 Rift.PackedData.columnTail55 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 7040 7168 Rift.PackedData.cols55
        (rest := Rift.PackedData.columnTail56) length55 c55 ct56
    have ct54 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6912 Rift.PackedData.columnTail54 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6912 7040 Rift.PackedData.cols54
        (rest := Rift.PackedData.columnTail55) length54 c54 ct55
    have ct53 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6784 Rift.PackedData.columnTail53 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6784 6912 Rift.PackedData.cols53
        (rest := Rift.PackedData.columnTail54) length53 c53 ct54
    have ct52 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6656 Rift.PackedData.columnTail52 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6656 6784 Rift.PackedData.cols52
        (rest := Rift.PackedData.columnTail53) length52 c52 ct53
    have ct51 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6528 Rift.PackedData.columnTail51 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6528 6656 Rift.PackedData.cols51
        (rest := Rift.PackedData.columnTail52) length51 c51 ct52
    have ct50 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6400 Rift.PackedData.columnTail50 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6400 6528 Rift.PackedData.cols50
        (rest := Rift.PackedData.columnTail51) length50 c50 ct51
    have ct49 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6272 Rift.PackedData.columnTail49 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6272 6400 Rift.PackedData.cols49
        (rest := Rift.PackedData.columnTail50) length49 c49 ct50
    have ct48 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6144 Rift.PackedData.columnTail48 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6144 6272 Rift.PackedData.cols48
        (rest := Rift.PackedData.columnTail49) length48 c48 ct49
    have ct47 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 6016 Rift.PackedData.columnTail47 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 6016 6144 Rift.PackedData.cols47
        (rest := Rift.PackedData.columnTail48) length47 c47 ct48
    have ct46 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 5888 Rift.PackedData.columnTail46 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 5888 6016 Rift.PackedData.cols46
        (rest := Rift.PackedData.columnTail47) length46 c46 ct47
    have ct45 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 5760 Rift.PackedData.columnTail45 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 5760 5888 Rift.PackedData.cols45
        (rest := Rift.PackedData.columnTail46) length45 c45 ct46
    have ct44 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 5632 Rift.PackedData.columnTail44 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 5632 5760 Rift.PackedData.cols44
        (rest := Rift.PackedData.columnTail45) length44 c44 ct45
    have ct43 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 5504 Rift.PackedData.columnTail43 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 5504 5632 Rift.PackedData.cols43
        (rest := Rift.PackedData.columnTail44) length43 c43 ct44
    have ct42 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 5376 Rift.PackedData.columnTail42 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 5376 5504 Rift.PackedData.cols42
        (rest := Rift.PackedData.columnTail43) length42 c42 ct43
    have ct41 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 5248 Rift.PackedData.columnTail41 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 5248 5376 Rift.PackedData.cols41
        (rest := Rift.PackedData.columnTail42) length41 c41 ct42
    have ct40 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 5120 Rift.PackedData.columnTail40 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 5120 5248 Rift.PackedData.cols40
        (rest := Rift.PackedData.columnTail41) length40 c40 ct41
    have ct39 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4992 Rift.PackedData.columnTail39 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4992 5120 Rift.PackedData.cols39
        (rest := Rift.PackedData.columnTail40) length39 c39 ct40
    have ct38 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4864 Rift.PackedData.columnTail38 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4864 4992 Rift.PackedData.cols38
        (rest := Rift.PackedData.columnTail39) length38 c38 ct39
    have ct37 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4736 Rift.PackedData.columnTail37 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4736 4864 Rift.PackedData.cols37
        (rest := Rift.PackedData.columnTail38) length37 c37 ct38
    have ct36 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4608 Rift.PackedData.columnTail36 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4608 4736 Rift.PackedData.cols36
        (rest := Rift.PackedData.columnTail37) length36 c36 ct37
    have ct35 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4480 Rift.PackedData.columnTail35 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4480 4608 Rift.PackedData.cols35
        (rest := Rift.PackedData.columnTail36) length35 c35 ct36
    have ct34 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4352 Rift.PackedData.columnTail34 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4352 4480 Rift.PackedData.cols34
        (rest := Rift.PackedData.columnTail35) length34 c34 ct35
    have ct33 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4224 Rift.PackedData.columnTail33 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4224 4352 Rift.PackedData.cols33
        (rest := Rift.PackedData.columnTail34) length33 c33 ct34
    have ct32 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 4096 Rift.PackedData.columnTail32 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 4096 4224 Rift.PackedData.cols32
        (rest := Rift.PackedData.columnTail33) length32 c32 ct33
    have ct31 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3968 Rift.PackedData.columnTail31 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3968 4096 Rift.PackedData.cols31
        (rest := Rift.PackedData.columnTail32) length31 c31 ct32
    have ct30 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3840 Rift.PackedData.columnTail30 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3840 3968 Rift.PackedData.cols30
        (rest := Rift.PackedData.columnTail31) length30 c30 ct31
    have ct29 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3712 Rift.PackedData.columnTail29 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3712 3840 Rift.PackedData.cols29
        (rest := Rift.PackedData.columnTail30) length29 c29 ct30
    have ct28 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3584 Rift.PackedData.columnTail28 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3584 3712 Rift.PackedData.cols28
        (rest := Rift.PackedData.columnTail29) length28 c28 ct29
    have ct27 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3456 Rift.PackedData.columnTail27 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3456 3584 Rift.PackedData.cols27
        (rest := Rift.PackedData.columnTail28) length27 c27 ct28
    have ct26 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3328 Rift.PackedData.columnTail26 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3328 3456 Rift.PackedData.cols26
        (rest := Rift.PackedData.columnTail27) length26 c26 ct27
    have ct25 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3200 Rift.PackedData.columnTail25 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3200 3328 Rift.PackedData.cols25
        (rest := Rift.PackedData.columnTail26) length25 c25 ct26
    have ct24 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 3072 Rift.PackedData.columnTail24 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 3072 3200 Rift.PackedData.cols24
        (rest := Rift.PackedData.columnTail25) length24 c24 ct25
    have ct23 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2944 Rift.PackedData.columnTail23 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2944 3072 Rift.PackedData.cols23
        (rest := Rift.PackedData.columnTail24) length23 c23 ct24
    have ct22 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2816 Rift.PackedData.columnTail22 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2816 2944 Rift.PackedData.cols22
        (rest := Rift.PackedData.columnTail23) length22 c22 ct23
    have ct21 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2688 Rift.PackedData.columnTail21 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2688 2816 Rift.PackedData.cols21
        (rest := Rift.PackedData.columnTail22) length21 c21 ct22
    have ct20 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2560 Rift.PackedData.columnTail20 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2560 2688 Rift.PackedData.cols20
        (rest := Rift.PackedData.columnTail21) length20 c20 ct21
    have ct19 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2432 Rift.PackedData.columnTail19 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2432 2560 Rift.PackedData.cols19
        (rest := Rift.PackedData.columnTail20) length19 c19 ct20
    have ct18 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2304 Rift.PackedData.columnTail18 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2304 2432 Rift.PackedData.cols18
        (rest := Rift.PackedData.columnTail19) length18 c18 ct19
    have ct17 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2176 Rift.PackedData.columnTail17 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2176 2304 Rift.PackedData.cols17
        (rest := Rift.PackedData.columnTail18) length17 c17 ct18
    have ct16 : Rift.PrimalWitness.checkColumnsBlocks Rift.Target.witnessData 2048 Rift.PackedData.columnTail16 = true :=
      Rift.PrimalWitness.checkColumnsBlocks_step Rift.Target.witnessData 2048 2176 Rift.PackedData.cols16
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
    have rt167 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail167 = true := by rfl
    have rt166 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail166 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows166
        (rest := Rift.PackedData.rowTail167)
        (by decide +kernel) rt167
    have rt165 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail165 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows165
        (rest := Rift.PackedData.rowTail166)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow165 Rift.PackedData.entries165 rfl (by decide +kernel)) rt166
    have rt164 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail164 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows164
        (rest := Rift.PackedData.rowTail165)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow164 Rift.PackedData.entries164 rfl (by decide +kernel)) rt165
    have rt163 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail163 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows163
        (rest := Rift.PackedData.rowTail164)
        (by decide +kernel) rt164
    have rt162 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail162 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows162
        (rest := Rift.PackedData.rowTail163)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow162 Rift.PackedData.entries162 rfl (by decide +kernel)) rt163
    have rt161 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail161 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows161
        (rest := Rift.PackedData.rowTail162)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow161 Rift.PackedData.entries161 rfl (by decide +kernel)) rt162
    have rt160 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail160 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows160
        (rest := Rift.PackedData.rowTail161)
        (by decide +kernel) rt161
    have rt159 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail159 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows159
        (rest := Rift.PackedData.rowTail160)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow159 Rift.PackedData.entries159 rfl (by decide +kernel)) rt160
    have rt158 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail158 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows158
        (rest := Rift.PackedData.rowTail159)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow158 Rift.PackedData.entries158 rfl (by decide +kernel)) rt159
    have rt157 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail157 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows157
        (rest := Rift.PackedData.rowTail158)
        (by decide +kernel) rt158
    have rt156 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail156 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows156
        (rest := Rift.PackedData.rowTail157)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow156 Rift.PackedData.entries156 rfl (by decide +kernel)) rt157
    have rt155 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail155 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows155
        (rest := Rift.PackedData.rowTail156)
        (by decide +kernel) rt156
    have rt154 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail154 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows154
        (rest := Rift.PackedData.rowTail155)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow154 Rift.PackedData.entries154 rfl (by decide +kernel)) rt155
    have rt153 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail153 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows153
        (rest := Rift.PackedData.rowTail154)
        (by decide +kernel) rt154
    have rt152 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail152 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows152
        (rest := Rift.PackedData.rowTail153)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow152 Rift.PackedData.entries152 rfl (by decide +kernel)) rt153
    have rt151 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail151 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows151
        (rest := Rift.PackedData.rowTail152)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow151 Rift.PackedData.entries151 rfl (by decide +kernel)) rt152
    have rt150 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail150 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows150
        (rest := Rift.PackedData.rowTail151)
        (by decide +kernel) rt151
    have rt149 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail149 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows149
        (rest := Rift.PackedData.rowTail150)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow149 Rift.PackedData.entries149 rfl (by decide +kernel)) rt150
    have rt148 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail148 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows148
        (rest := Rift.PackedData.rowTail149)
        (by decide +kernel) rt149
    have rt147 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail147 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows147
        (rest := Rift.PackedData.rowTail148)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow147 Rift.PackedData.entries147 rfl (by decide +kernel)) rt148
    have rt146 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail146 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows146
        (rest := Rift.PackedData.rowTail147)
        (by decide +kernel) rt147
    have rt145 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail145 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows145
        (rest := Rift.PackedData.rowTail146)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow145 Rift.PackedData.entries145 rfl (by decide +kernel)) rt146
    have rt144 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail144 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows144
        (rest := Rift.PackedData.rowTail145)
        (by decide +kernel) rt145
    have rt143 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail143 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows143
        (rest := Rift.PackedData.rowTail144)
        (by decide +kernel) rt144
    have rt142 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail142 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows142
        (rest := Rift.PackedData.rowTail143)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow142 Rift.PackedData.entries142 rfl (by decide +kernel)) rt143
    have rt141 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail141 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows141
        (rest := Rift.PackedData.rowTail142)
        (by decide +kernel) rt142
    have rt140 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail140 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows140
        (rest := Rift.PackedData.rowTail141)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow140 Rift.PackedData.entries140 rfl (by decide +kernel)) rt141
    have rt139 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail139 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows139
        (rest := Rift.PackedData.rowTail140)
        (by decide +kernel) rt140
    have rt138 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail138 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows138
        (rest := Rift.PackedData.rowTail139)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow138 Rift.PackedData.entries138 rfl (by decide +kernel)) rt139
    have rt137 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail137 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows137
        (rest := Rift.PackedData.rowTail138)
        (by decide +kernel) rt138
    have rt136 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail136 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows136
        (rest := Rift.PackedData.rowTail137)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow136 Rift.PackedData.entries136 rfl (by decide +kernel)) rt137
    have rt135 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail135 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows135
        (rest := Rift.PackedData.rowTail136)
        (by decide +kernel) rt136
    have rt134 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail134 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows134
        (rest := Rift.PackedData.rowTail135)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow134 Rift.PackedData.entries134 rfl (by decide +kernel)) rt135
    have rt133 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail133 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows133
        (rest := Rift.PackedData.rowTail134)
        (by decide +kernel) rt134
    have rt132 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail132 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows132
        (rest := Rift.PackedData.rowTail133)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow132 Rift.PackedData.entries132 rfl (by decide +kernel)) rt133
    have rt131 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail131 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows131
        (rest := Rift.PackedData.rowTail132)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow131 Rift.PackedData.entries131 rfl (by decide +kernel)) rt132
    have rt130 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail130 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows130
        (rest := Rift.PackedData.rowTail131)
        (by decide +kernel) rt131
    have rt129 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail129 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows129
        (rest := Rift.PackedData.rowTail130)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow129 Rift.PackedData.entries129 rfl (by decide +kernel)) rt130
    have rt128 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail128 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows128
        (rest := Rift.PackedData.rowTail129)
        (by decide +kernel) rt129
    have rt127 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail127 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows127
        (rest := Rift.PackedData.rowTail128)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow127 Rift.PackedData.entries127 rfl (by decide +kernel)) rt128
    have rt126 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail126 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows126
        (rest := Rift.PackedData.rowTail127)
        (by decide +kernel) rt127
    have rt125 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail125 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows125
        (rest := Rift.PackedData.rowTail126)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow125 Rift.PackedData.entries125 rfl (by decide +kernel)) rt126
    have rt124 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail124 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows124
        (rest := Rift.PackedData.rowTail125)
        (by decide +kernel) rt125
    have rt123 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail123 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows123
        (rest := Rift.PackedData.rowTail124)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow123 Rift.PackedData.entries123 rfl (by decide +kernel)) rt124
    have rt122 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail122 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows122
        (rest := Rift.PackedData.rowTail123)
        (by decide +kernel) rt123
    have rt121 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail121 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows121
        (rest := Rift.PackedData.rowTail122)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow121 Rift.PackedData.entries121 rfl (by decide +kernel)) rt122
    have rt120 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail120 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows120
        (rest := Rift.PackedData.rowTail121)
        (by decide +kernel) rt121
    have rt119 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail119 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows119
        (rest := Rift.PackedData.rowTail120)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow119 Rift.PackedData.entries119 rfl (by decide +kernel)) rt120
    have rt118 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail118 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows118
        (rest := Rift.PackedData.rowTail119)
        (by decide +kernel) rt119
    have rt117 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail117 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows117
        (rest := Rift.PackedData.rowTail118)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow117 Rift.PackedData.entries117 rfl (by decide +kernel)) rt118
    have rt116 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail116 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows116
        (rest := Rift.PackedData.rowTail117)
        (by decide +kernel) rt117
    have rt115 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail115 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows115
        (rest := Rift.PackedData.rowTail116)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow115 Rift.PackedData.entries115 rfl (by decide +kernel)) rt116
    have rt114 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail114 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows114
        (rest := Rift.PackedData.rowTail115)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow114 Rift.PackedData.entries114 rfl (by decide +kernel)) rt115
    have rt113 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail113 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows113
        (rest := Rift.PackedData.rowTail114)
        (by decide +kernel) rt114
    have rt112 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail112 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows112
        (rest := Rift.PackedData.rowTail113)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow112 Rift.PackedData.entries112 rfl (by decide +kernel)) rt113
    have rt111 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail111 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows111
        (rest := Rift.PackedData.rowTail112)
        (by decide +kernel) rt112
    have rt110 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail110 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows110
        (rest := Rift.PackedData.rowTail111)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow110 Rift.PackedData.entries110 rfl (by decide +kernel)) rt111
    have rt109 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail109 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows109
        (rest := Rift.PackedData.rowTail110)
        (by decide +kernel) rt110
    have rt108 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail108 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows108
        (rest := Rift.PackedData.rowTail109)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow108 Rift.PackedData.entries108 rfl (by decide +kernel)) rt109
    have rt107 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail107 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows107
        (rest := Rift.PackedData.rowTail108)
        (by decide +kernel) rt108
    have rt106 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail106 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows106
        (rest := Rift.PackedData.rowTail107)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow106 Rift.PackedData.entries106 rfl (by decide +kernel)) rt107
    have rt105 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail105 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows105
        (rest := Rift.PackedData.rowTail106)
        (by decide +kernel) rt106
    have rt104 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail104 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows104
        (rest := Rift.PackedData.rowTail105)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow104 Rift.PackedData.entries104 rfl (by decide +kernel)) rt105
    have rt103 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail103 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows103
        (rest := Rift.PackedData.rowTail104)
        (by decide +kernel) rt104
    have rt102 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail102 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows102
        (rest := Rift.PackedData.rowTail103)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow102 Rift.PackedData.entries102 rfl (by decide +kernel)) rt103
    have rt101 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail101 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows101
        (rest := Rift.PackedData.rowTail102)
        (by decide +kernel) rt102
    have rt100 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail100 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows100
        (rest := Rift.PackedData.rowTail101)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow100 Rift.PackedData.entries100 rfl (by decide +kernel)) rt101
    have rt99 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail99 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows99
        (rest := Rift.PackedData.rowTail100)
        (by decide +kernel) rt100
    have rt98 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail98 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows98
        (rest := Rift.PackedData.rowTail99)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow98 Rift.PackedData.entries98 rfl (by decide +kernel)) rt99
    have rt97 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail97 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows97
        (rest := Rift.PackedData.rowTail98)
        (by decide +kernel) rt98
    have rt96 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail96 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows96
        (rest := Rift.PackedData.rowTail97)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow96 Rift.PackedData.entries96 rfl (by decide +kernel)) rt97
    have rt95 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail95 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows95
        (rest := Rift.PackedData.rowTail96)
        (by decide +kernel) rt96
    have rt94 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail94 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows94
        (rest := Rift.PackedData.rowTail95)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow94 Rift.PackedData.entries94 rfl (by decide +kernel)) rt95
    have rt93 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail93 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows93
        (rest := Rift.PackedData.rowTail94)
        (by decide +kernel) rt94
    have rt92 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail92 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows92
        (rest := Rift.PackedData.rowTail93)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow92 Rift.PackedData.entries92 rfl (by decide +kernel)) rt93
    have rt91 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail91 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows91
        (rest := Rift.PackedData.rowTail92)
        (by decide +kernel) rt92
    have rt90 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail90 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows90
        (rest := Rift.PackedData.rowTail91)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow90 Rift.PackedData.entries90 rfl (by decide +kernel)) rt91
    have rt89 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail89 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows89
        (rest := Rift.PackedData.rowTail90)
        (by decide +kernel) rt90
    have rt88 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail88 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows88
        (rest := Rift.PackedData.rowTail89)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow88 Rift.PackedData.entries88 rfl (by decide +kernel)) rt89
    have rt87 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail87 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows87
        (rest := Rift.PackedData.rowTail88)
        (by decide +kernel) rt88
    have rt86 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail86 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows86
        (rest := Rift.PackedData.rowTail87)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow86 Rift.PackedData.entries86 rfl (by decide +kernel)) rt87
    have rt85 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail85 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows85
        (rest := Rift.PackedData.rowTail86)
        (by decide +kernel) rt86
    have rt84 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail84 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows84
        (rest := Rift.PackedData.rowTail85)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow84 Rift.PackedData.entries84 rfl (by decide +kernel)) rt85
    have rt83 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail83 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows83
        (rest := Rift.PackedData.rowTail84)
        (by decide +kernel) rt84
    have rt82 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail82 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows82
        (rest := Rift.PackedData.rowTail83)
        (by decide +kernel) rt83
    have rt81 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail81 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows81
        (rest := Rift.PackedData.rowTail82)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow81 Rift.PackedData.entries81 rfl (by decide +kernel)) rt82
    have rt80 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail80 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows80
        (rest := Rift.PackedData.rowTail81)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow80 Rift.PackedData.entries80 rfl (by decide +kernel)) rt81
    have rt79 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail79 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows79
        (rest := Rift.PackedData.rowTail80)
        (by decide +kernel) rt80
    have rt78 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail78 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows78
        (rest := Rift.PackedData.rowTail79)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow78 Rift.PackedData.entries78 rfl (by decide +kernel)) rt79
    have rt77 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail77 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows77
        (rest := Rift.PackedData.rowTail78)
        (by decide +kernel) rt78
    have rt76 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail76 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows76
        (rest := Rift.PackedData.rowTail77)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow76 Rift.PackedData.entries76 rfl (by decide +kernel)) rt77
    have rt75 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail75 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows75
        (rest := Rift.PackedData.rowTail76)
        (by decide +kernel) rt76
    have rt74 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail74 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows74
        (rest := Rift.PackedData.rowTail75)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow74 Rift.PackedData.entries74 rfl (by decide +kernel)) rt75
    have rt73 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail73 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows73
        (rest := Rift.PackedData.rowTail74)
        (by decide +kernel) rt74
    have rt72 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail72 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows72
        (rest := Rift.PackedData.rowTail73)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow72 Rift.PackedData.entries72 rfl (by decide +kernel)) rt73
    have rt71 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail71 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows71
        (rest := Rift.PackedData.rowTail72)
        (by decide +kernel) rt72
    have rt70 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail70 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows70
        (rest := Rift.PackedData.rowTail71)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow70 Rift.PackedData.entries70 rfl (by decide +kernel)) rt71
    have rt69 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail69 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows69
        (rest := Rift.PackedData.rowTail70)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow69 Rift.PackedData.entries69 rfl (by decide +kernel)) rt70
    have rt68 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail68 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows68
        (rest := Rift.PackedData.rowTail69)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow68 Rift.PackedData.entries68 rfl (by decide +kernel)) rt69
    have rt67 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail67 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows67
        (rest := Rift.PackedData.rowTail68)
        (by decide +kernel) rt68
    have rt66 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail66 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows66
        (rest := Rift.PackedData.rowTail67)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow66 Rift.PackedData.entries66 rfl (by decide +kernel)) rt67
    have rt65 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail65 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows65
        (rest := Rift.PackedData.rowTail66)
        (by decide +kernel) rt66
    have rt64 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail64 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows64
        (rest := Rift.PackedData.rowTail65)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow64 Rift.PackedData.entries64 rfl (by decide +kernel)) rt65
    have rt63 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail63 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows63
        (rest := Rift.PackedData.rowTail64)
        (by decide +kernel) rt64
    have rt62 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail62 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows62
        (rest := Rift.PackedData.rowTail63)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow62 Rift.PackedData.entries62 rfl (by decide +kernel)) rt63
    have rt61 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail61 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows61
        (rest := Rift.PackedData.rowTail62)
        (by decide +kernel) rt62
    have rt60 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail60 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows60
        (rest := Rift.PackedData.rowTail61)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow60 Rift.PackedData.entries60 rfl (by decide +kernel)) rt61
    have rt59 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail59 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows59
        (rest := Rift.PackedData.rowTail60)
        (by decide +kernel) rt60
    have rt58 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail58 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows58
        (rest := Rift.PackedData.rowTail59)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow58 Rift.PackedData.entries58 rfl (by decide +kernel)) rt59
    have rt57 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail57 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows57
        (rest := Rift.PackedData.rowTail58)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow57 Rift.PackedData.entries57 rfl (by decide +kernel)) rt58
    have rt56 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail56 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows56
        (rest := Rift.PackedData.rowTail57)
        (by decide +kernel) rt57
    have rt55 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail55 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows55
        (rest := Rift.PackedData.rowTail56)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow55 Rift.PackedData.entries55 rfl (by decide +kernel)) rt56
    have rt54 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail54 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows54
        (rest := Rift.PackedData.rowTail55)
        (by decide +kernel) rt55
    have rt53 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail53 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows53
        (rest := Rift.PackedData.rowTail54)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow53 Rift.PackedData.entries53 rfl (by decide +kernel)) rt54
    have rt52 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail52 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows52
        (rest := Rift.PackedData.rowTail53)
        (by decide +kernel) rt53
    have rt51 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail51 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows51
        (rest := Rift.PackedData.rowTail52)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow51 Rift.PackedData.entries51 rfl (by decide +kernel)) rt52
    have rt50 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail50 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows50
        (rest := Rift.PackedData.rowTail51)
        (by decide +kernel) rt51
    have rt49 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail49 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows49
        (rest := Rift.PackedData.rowTail50)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow49 Rift.PackedData.entries49 rfl (by decide +kernel)) rt50
    have rt48 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail48 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows48
        (rest := Rift.PackedData.rowTail49)
        (by decide +kernel) rt49
    have rt47 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail47 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows47
        (rest := Rift.PackedData.rowTail48)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow47 Rift.PackedData.entries47 rfl (by decide +kernel)) rt48
    have rt46 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail46 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows46
        (rest := Rift.PackedData.rowTail47)
        (by decide +kernel) rt47
    have rt45 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail45 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows45
        (rest := Rift.PackedData.rowTail46)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow45 Rift.PackedData.entries45 rfl (by decide +kernel)) rt46
    have rt44 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail44 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows44
        (rest := Rift.PackedData.rowTail45)
        (by decide +kernel) rt45
    have rt43 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail43 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows43
        (rest := Rift.PackedData.rowTail44)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow43 Rift.PackedData.entries43 rfl (by decide +kernel)) rt44
    have rt42 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail42 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows42
        (rest := Rift.PackedData.rowTail43)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow42 Rift.PackedData.entries42 rfl (by decide +kernel)) rt43
    have rt41 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail41 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows41
        (rest := Rift.PackedData.rowTail42)
        (by decide +kernel) rt42
    have rt40 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail40 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows40
        (rest := Rift.PackedData.rowTail41)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow40 Rift.PackedData.entries40 rfl (by decide +kernel)) rt41
    have rt39 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail39 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows39
        (rest := Rift.PackedData.rowTail40)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow39 Rift.PackedData.entries39 rfl (by decide +kernel)) rt40
    have rt38 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail38 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows38
        (rest := Rift.PackedData.rowTail39)
        (by decide +kernel) rt39
    have rt37 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail37 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows37
        (rest := Rift.PackedData.rowTail38)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow37 Rift.PackedData.entries37 rfl (by decide +kernel)) rt38
    have rt36 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail36 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows36
        (rest := Rift.PackedData.rowTail37)
        (by decide +kernel) rt37
    have rt35 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail35 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows35
        (rest := Rift.PackedData.rowTail36)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow35 Rift.PackedData.entries35 rfl (by decide +kernel)) rt36
    have rt34 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail34 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows34
        (rest := Rift.PackedData.rowTail35)
        (by decide +kernel) rt35
    have rt33 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail33 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows33
        (rest := Rift.PackedData.rowTail34)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow33 Rift.PackedData.entries33 rfl (by decide +kernel)) rt34
    have rt32 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail32 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows32
        (rest := Rift.PackedData.rowTail33)
        (by decide +kernel) rt33
    have rt31 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail31 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows31
        (rest := Rift.PackedData.rowTail32)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow31 Rift.PackedData.entries31 rfl (by decide +kernel)) rt32
    have rt30 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail30 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows30
        (rest := Rift.PackedData.rowTail31)
        (by decide +kernel) rt31
    have rt29 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail29 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows29
        (rest := Rift.PackedData.rowTail30)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow29 Rift.PackedData.entries29 rfl (by decide +kernel)) rt30
    have rt28 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail28 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows28
        (rest := Rift.PackedData.rowTail29)
        (by decide +kernel) rt29
    have rt27 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail27 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows27
        (rest := Rift.PackedData.rowTail28)
        (by decide +kernel) rt28
    have rt26 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail26 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows26
        (rest := Rift.PackedData.rowTail27)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow26 Rift.PackedData.entries26 rfl (by decide +kernel)) rt27
    have rt25 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail25 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows25
        (rest := Rift.PackedData.rowTail26)
        (by decide +kernel) rt26
    have rt24 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail24 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows24
        (rest := Rift.PackedData.rowTail25)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow24 Rift.PackedData.entries24 rfl (by decide +kernel)) rt25
    have rt23 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail23 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows23
        (rest := Rift.PackedData.rowTail24)
        (by decide +kernel) rt24
    have rt22 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail22 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows22
        (rest := Rift.PackedData.rowTail23)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow22 Rift.PackedData.entries22 rfl (by decide +kernel)) rt23
    have rt21 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail21 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows21
        (rest := Rift.PackedData.rowTail22)
        (by decide +kernel) rt22
    have rt20 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail20 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows20
        (rest := Rift.PackedData.rowTail21)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow20 Rift.PackedData.entries20 rfl (by decide +kernel)) rt21
    have rt19 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail19 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows19
        (rest := Rift.PackedData.rowTail20)
        (by decide +kernel) rt20
    have rt18 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail18 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows18
        (rest := Rift.PackedData.rowTail19)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow18 Rift.PackedData.entries18 rfl (by decide +kernel)) rt19
    have rt17 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail17 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows17
        (rest := Rift.PackedData.rowTail18)
        (by decide +kernel) rt18
    have rt16 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail16 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows16
        (rest := Rift.PackedData.rowTail17)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow16 Rift.PackedData.entries16 rfl (by decide +kernel)) rt17
    have rt15 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail15 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows15
        (rest := Rift.PackedData.rowTail16)
        (by decide +kernel) rt16
    have rt14 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail14 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows14
        (rest := Rift.PackedData.rowTail15)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow14 Rift.PackedData.entries14 rfl (by decide +kernel)) rt15
    have rt13 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail13 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows13
        (rest := Rift.PackedData.rowTail14)
        (by decide +kernel) rt14
    have rt12 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail12 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows12
        (rest := Rift.PackedData.rowTail13)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow12 Rift.PackedData.entries12 rfl (by decide +kernel)) rt13
    have rt11 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail11 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows11
        (rest := Rift.PackedData.rowTail12)
        (by decide +kernel) rt12
    have rt10 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail10 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows10
        (rest := Rift.PackedData.rowTail11)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow10 Rift.PackedData.entries10 rfl (by decide +kernel)) rt11
    have rt9 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail9 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows9
        (rest := Rift.PackedData.rowTail10)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow9 Rift.PackedData.entries9 rfl (by decide +kernel)) rt10
    have rt8 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail8 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows8
        (rest := Rift.PackedData.rowTail9)
        (by decide +kernel) rt9
    have rt7 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail7 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows7
        (rest := Rift.PackedData.rowTail8)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow7 Rift.PackedData.entries7 rfl (by decide +kernel)) rt8
    have rt6 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail6 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows6
        (rest := Rift.PackedData.rowTail7)
        (by decide +kernel) rt7
    have rt5 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail5 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows5
        (rest := Rift.PackedData.rowTail6)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow5 Rift.PackedData.entries5 rfl (by decide +kernel)) rt6
    have rt4 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail4 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows4
        (rest := Rift.PackedData.rowTail5)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow4 Rift.PackedData.entries4 rfl (by decide +kernel)) rt5
    have rt3 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail3 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows3
        (rest := Rift.PackedData.rowTail4)
        (by decide +kernel) rt4
    have rt2 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail2 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows2
        (rest := Rift.PackedData.rowTail3)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow2 Rift.PackedData.entries2 rfl (by decide +kernel)) rt3
    have rt1 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail1 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows1
        (rest := Rift.PackedData.rowTail2)
        (Rift.PrimalWitness.checkSingletonRow_of_blocks Rift.Target.witnessData
          Rift.PackedData.denseRow1 Rift.PackedData.entries1 rfl (by decide +kernel)) rt2
    have rt0 : Rift.PrimalWitness.checkRowsBlocks Rift.Target.witnessData Rift.PackedData.rowTail0 = true :=
      Rift.PrimalWitness.checkRowsBlocks_step Rift.Target.witnessData Rift.PackedData.rows0
        (rest := Rift.PackedData.rowTail1)
        (by decide +kernel) rt1
    change Rift.PackedData.rowBlocks.flatten.all (Rift.PrimalWitness.rowOK Rift.Target.witnessData) = true
    rw [Rift.PrimalWitness.checkRowsBlocks_flatten]
    exact rt0

  exact Rift.PrimalWitness.disproves_sound_of_parts Rift.Target.model Rift.Target.witnessData Rift.Target.witnessObjective Rift.Target.bound shape columns rows (by decide +kernel) (by decide +kernel)
