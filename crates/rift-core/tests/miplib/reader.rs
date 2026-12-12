use rift_core::{
    bounds::ObjectiveSense,
    miplib::{
        Model, ModelMetadata, SolutionChecker, VariableKind, VerificationError, read_exact_model,
        read_model,
    },
};

fn parse(input: &[u8]) -> Result<Model, VerificationError> {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), input).unwrap();
    read_model(file.path(), || false)
}

fn metadata(input: &str) -> ModelMetadata {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), input).unwrap();
    SolutionChecker::new(file.path())
        .unwrap()
        .inspect(|| false)
        .unwrap()
}

fn model(input: &str) -> Model {
    parse(input.as_bytes()).expect("valid MPS")
}

#[test]
fn parses_original_matrix_and_named_maximization_objective() {
    let input = "\
NAME test FREE
OBJNAME cost
OBJSENSE
 MAX
ROWS
 N ignored
 N cost
 E eq_negative
 E eq_positive
 L limit
 G floor
 E empty
COLUMNS
 z ignored 111 cost 2.5D+1
 z eq_negative 2 eq_positive 5
 a eq_negative 1 limit -7
 z eq_negative 3 limit 1e-25
 z floor 4
 zero
 a cost -7
RHS
 group cost -3.5 eq_negative 10
 group eq_positive 10 limit 10
 group floor -2
RANGES
 group eq_negative -2 eq_positive 3
 group limit -4 floor -1
BOUNDS
 FR group z
ENDATA
";
    let model = model(input);
    let metadata = metadata(input);
    assert_eq!(metadata.name.as_ref(), "test");
    assert_eq!(model.sense, ObjectiveSense::Maximize);
    assert_eq!(model.objective_offset, 3.5);
    assert_eq!(model.objective, [25.0, -7.0, 0.0]);
    assert_eq!(metadata.column_order.join(","), "z,a,zero");
    let bounds: Vec<_> = model
        .rows
        .iter()
        .map(|row| (row.lower, row.upper))
        .collect();
    assert_eq!(
        bounds,
        [
            (8.0, 10.0),
            (10.0, 13.0),
            (6.0, 10.0),
            (-2.0, -1.0),
            (0.0, 0.0)
        ]
    );
    assert_eq!(model.matrix.offsets, [0, 2, 3, 5, 6, 6]);
    assert_eq!(model.matrix.indices, [0, 1, 0, 0, 1, 0]);
    assert_eq!(model.matrix.values, [5.0, 1.0, 5.0, 1e-25, -7.0, 4.0]);
}

#[test]
fn parses_fixed_cards_with_spaces_and_empty_group_field() {
    let card = |name: &str, r1: &str, v1: &str, r2: &str, v2: &str| {
        format!("    {name:<8}  {r1:<8}  {v1:>12}   {r2:<8}  {v2:>12}\n")
    };
    let input = [
        "NAME FIXED\nROWS\n N  MY COST\n L  MY ROW\nCOLUMNS\n".to_owned(),
        card("col one", "MY COST", "2", "MY ROW", "5"),
        "RHS\n".into(),
        card("", "MY ROW", "7", "MY COST", "-3"),
        "BOUNDS\n FR           col one\nENDATA\n".into(),
    ]
    .concat();
    let model = model(&input);
    assert_eq!(model.columns[0].name.as_ref(), "col one");
    assert_eq!(metadata(&input).sol_aliases, vec![(0, "col_one".into())]);
    assert_eq!(&*model.rows[0].name, "MY ROW");
    assert_eq!(model.rows[0].upper, 7.0);
    assert_eq!(model.matrix.values, [5.0]);
    assert_eq!(model.objective, [2.0]);
    assert_eq!(model.objective_offset, 3.0);
    assert_eq!(model.columns[0].lower, f64::NEG_INFINITY);
}

#[test]
fn integer_defaults_and_explicit_bound_types() {
    let model = model(
        "\
ROWS
 N obj
COLUMNS
 mark0 'MARKER' 'INTORG'
 implicit obj 1
 lower_only obj 1
 mark1 'MARKER' 'INTEND'
 plain obj 1
 free obj 1
 minus obj 1
 plus obj 1
 fixed obj 1
 binary obj 1
 ints obj 1
 negative obj 1
BOUNDS
 LO b lower_only 2
 FR b free
 MI b minus
 PL b plus
 FX b fixed 3
 BV b binary
 LI b ints -2
 UI b ints 5
 UP b negative -1
ENDATA",
    );
    let bounds: Vec<_> = model
        .columns
        .iter()
        .map(|col| (col.lower, col.upper, col.kind))
        .collect();
    use VariableKind::{Continuous as C, Integer as I};
    let inf = f64::INFINITY;
    assert_eq!(
        bounds,
        [
            (0.0, 1.0, I),
            (2.0, inf, I),
            (0.0, inf, C),
            (-inf, inf, C),
            (-inf, inf, C),
            (0.0, inf, C),
            (3.0, 3.0, C),
            (0.0, 1.0, I),
            (-2.0, 5.0, I),
            (-inf, -1.0, C),
        ]
    );
}

#[test]
fn handles_zero_variables_and_cancelling_duplicates() {
    let empty = model("NAME Z\nROWS\n E empty\nCOLUMNS\nENDATA\n");
    assert!(empty.columns.is_empty());
    assert_eq!(empty.matrix.offsets, [0, 0]);
    let model = model(
        "ROWS\n N cost\n E row\nCOLUMNS\n x cost 1e16 row 8\n y row 0\n x cost 1 row -8\n x cost -1e16\nENDATA",
    );
    assert_eq!(
        model
            .columns
            .iter()
            .map(|column| &*column.name)
            .collect::<Vec<_>>(),
        ["x", "y"]
    );
    assert_eq!(model.matrix.offsets, [0, 0]);
    assert_eq!(model.objective, [1.0, 0.0]);
}

#[test]
fn rejects_unsupported_and_ambiguous_models() {
    let prefix = "ROWS\n N obj\n L r\nCOLUMNS\n x obj 0 r 1\n";
    for section in [
        "SOS\n",
        "QCMATRIX r\n",
        "INDICATORS\n",
        "GENCONS\n",
        "BOUNDS\n SC b x 3\n",
        "BOUNDS\n SI b x 3\n",
        "RHS\n a obj 0\n b r 1\n",
        "RANGES\n a r 0\n b r 1\n",
        "BOUNDS\n LO a x 0\n UP b x 1\n",
    ] {
        let input = format!("{prefix}{section}ENDATA\n");
        assert!(
            matches!(
                parse(input.as_bytes()),
                Err(VerificationError::Checker { .. })
            ),
            "{input}"
        );
    }
    assert!(matches!(
        parse(&b"ROWS\n N obj 1 1 0 0\nCOLUMNS\nENDATA\n"[..]),
        Err(VerificationError::Checker { .. })
    ));
}

#[test]
fn rejects_invalid_references_syntax_and_numbers() {
    for input in [
        "ROWS\n N o\nCOLUMNS\n x bad 1\nENDATA",
        "ROWS\n N o\nCOLUMNS\n x o 1\nBOUNDS\n BV B bad\nENDATA",
        "ROWS\n N o\nCOLUMNS\n m 'MARKER' 'INTORG'\n x o 1\nENDATA",
        "ROWS\n N o\nCOLUMNS\n x o 1\nRHS\n b bad 1\nENDATA",
        "OBJNAME missing\nROWS\n N o\nCOLUMNS\nENDATA",
        "ROWS\n N o\nCOLUMNS\n x o 1\n",
        "ROWS\n N o\nCOLUMNS\n x o 1\nENDATA\nROWS\n",
        "ROWS\n N o\nCOLUMNS\n x o 1e308\n x o 1e308\nENDATA",
        "ROWS\n G r\nCOLUMNS\n x r 1\nRHS\n b r 1e308\nRANGES\n b r 1e308\nENDATA",
    ] {
        assert!(
            matches!(
                parse(input.as_bytes()),
                Err(VerificationError::Checker { .. })
            ),
            "{input}"
        );
    }
    for value in ["nan", "inf", "1e310", "xyz", "1e-9999", "12d"] {
        let text = format!("ROWS\n N o\nCOLUMNS\n x o {value}\nENDATA");
        assert!(
            matches!(
                parse(text.as_bytes()),
                Err(VerificationError::Checker { .. })
            ),
            "{text}"
        );
    }
}

#[test]
fn parsing_can_be_interrupted() {
    assert!(matches!(
        read_model(std::path::Path::new("unused.mps"), || true),
        Err(VerificationError::Interrupted)
    ));
}

#[test]
fn exact_export_preserves_original_numbers_and_domains() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        file.path(),
        "\
NAME exact FREE
OBJSENSE MAX
ROWS
 N obj
 L row
COLUMNS
 marker0 'MARKER' 'INTORG'
 x obj 9007199254740993 row 0.1
 marker1 'MARKER' 'INTEND'
 y obj 1e-400 row -0.2
 z
RHS
 g obj -0.3 row 0.4
RANGES
 g row 0.05
BOUNDS
 MI b y
 UP b y 1.5
ENDATA
",
    )
    .unwrap();
    let exact = read_exact_model(file.path(), || false).unwrap();
    assert_eq!(exact.sense, ObjectiveSense::Maximize);
    assert_eq!(&*exact.objective_offset, "3/10");
    assert_eq!(&*exact.objective[0], "9007199254740993");
    assert_eq!(&*exact.objective[1], format!("1/1{}", "0".repeat(400)));
    assert_eq!(&*exact.objective[2], "0");
    assert_eq!(exact.columns[0].kind, VariableKind::Integer);
    assert_eq!(exact.columns[0].lower.as_deref(), Some("0"));
    assert_eq!(exact.columns[0].upper.as_deref(), Some("1"));
    assert_eq!(exact.columns[1].lower.as_deref(), None);
    assert_eq!(exact.columns[1].upper.as_deref(), Some("3/2"));
    assert_eq!(exact.columns[2].lower.as_deref(), Some("0"));
    assert_eq!(exact.columns[2].upper.as_deref(), None);
    assert_eq!(exact.rows[0].lower.as_deref(), Some("7/20"));
    assert_eq!(exact.rows[0].upper.as_deref(), Some("2/5"));
    assert_eq!(exact.matrix.offsets, [0, 2]);
    assert_eq!(exact.matrix.indices, [0, 1]);
    assert_eq!(&*exact.matrix.values[0], "1/10");
    assert_eq!(&*exact.matrix.values[1], "-1/5");
    assert_eq!(read_model(file.path(), || false).unwrap().objective[1], 0.0);
}

#[test]
fn exact_export_reports_unsupported_extensions_and_ambiguous_vectors() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let start = "ROWS\n N obj\n L r\nCOLUMNS\n x obj 0 r 1\n";
    for extension in [
        "SOS\n",
        "QUADOBJ\n",
        "INDICATORS\n",
        "BOUNDS\n SC b x 3\n",
        "RHS\n a obj 0\n b r 1\n",
    ] {
        let input = format!("{start}{extension}ENDATA\n");
        std::fs::write(file.path(), &input).unwrap();
        assert!(
            matches!(
                read_exact_model(file.path(), || false),
                Err(VerificationError::ExactModelUnsupported { .. })
            ),
            "{input}"
        );
    }

    let input = "ROWS\n N obj\nUSERCUTS\n L extra\nCOLUMNS\n x obj 1 extra 2\nENDATA\n";
    std::fs::write(file.path(), input).unwrap();
    assert!(read_model(file.path(), || false).is_ok());
    assert!(matches!(
        read_exact_model(file.path(), || false),
        Err(VerificationError::ExactModelUnsupported { .. })
    ));
}
