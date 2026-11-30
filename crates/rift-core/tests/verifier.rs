use rift_core::{
    mps::parse,
    solution::Solution,
    verifier::{Tolerances, VerificationError, verify},
};

#[test]
fn named_sparse_mapping_requires_explicit_default_and_known_distinct_names() {
    let model = parse(&b"ROWS\n N o\nCOLUMNS\n x o 3\n y o 2\nRHS\n r o -1\nENDATA"[..]).unwrap();
    let run = |text| {
        verify(
            &model,
            serde_json::from_str(text).unwrap(),
            Tolerances::default(),
        )
    };
    let good =
        run(r#"{"schema_version":1,"format":"named_sparse","default_value":0,"values":{"x":2}}"#)
            .expect("valid sparse solution");
    assert_eq!(good.values, [2.0, 0.0]);
    assert_eq!(good.quality.objective.get(), 7.0);
    for bad in [
        r#"{"schema_version":1,"format":"named_sparse","values":{"x":2}}"#,
        r#"{"schema_version":1,"format":"named_sparse","default_value":1,"values":{}}"#,
        r#"{"schema_version":1,"format":"named_sparse","default_value":0,"values":{"z":0}}"#,
        r#"{"schema_version":5,"format":"dense","values":[1,0]}"#,
        r#"{"schema_version":1,"format":"dense","values":[1]}"#,
    ] {
        assert!(
            matches!(run(bad), Err(VerificationError::Solution { .. })),
            "{bad}"
        );
    }
    for malformed in [
        r#"{"schema_version":1,"format":"named_sparse","values":{"x":1,"x":2}}"#,
        r#"{"schema_version":1,"format":"dense","values":[1e999,0]}"#,
        r#"{"schema_version":1,"format":"dense","values":[null,0]}"#,
    ] {
        assert!(
            serde_json::from_str::<Solution>(malformed).is_err(),
            "{malformed}"
        );
    }
}

#[test]
fn checks_rounded_integer_values_against_original_rows() {
    let model = parse(&b"ROWS\n N o\n E fix\nCOLUMNS\n x o 1 fix 10\nRHS\n r fix 9.999995\nBOUNDS\n BV b x\nENDATA"[..]).unwrap();
    assert!(matches!(
        verify(&model, Solution::dense(vec![0.9999995]), Tolerances::default()),
        Err(VerificationError::RowViolation { row, activity: 10.0, .. }) if &*row == "fix"
    ));
    assert!(matches!(
        verify(&model, Solution::dense(vec![0.9]), Tolerances::default()),
        Err(VerificationError::IntegralityViolation { .. })
    ));
    assert!(matches!(
        verify(&model, Solution::dense(vec![2.0]), Tolerances::default()),
        Err(VerificationError::BoundViolation { .. })
    ));
    assert!(matches!(
        verify(
            &model,
            Solution::dense(vec![f64::NAN]),
            Tolerances::default()
        ),
        Err(VerificationError::NonFinite { .. })
    ));
}

#[test]
fn only_canonical_rounded_values_support_the_objective() {
    let model = parse(&b"ROWS\n N o\n E fix\nCOLUMNS\n x o 10000000 fix 1\nRHS\n r fix 1 o -7\nBOUNDS\n BV b x\nENDATA"[..]).unwrap();
    let checked = verify(
        &model,
        Solution::dense(vec![0.9999995]),
        Tolerances::default(),
    )
    .unwrap();
    assert_eq!(checked.values, [1.0]);
    assert_eq!(checked.quality.objective.get(), 10000007.0);
    assert!(checked.quality.max_integrality_violation.get() > 0.0);
}

#[test]
fn severe_cancellation_is_checked_in_the_original_row() {
    let model = parse(&b"ROWS\n N o\n E eq\nCOLUMNS\n x o 1e20 eq 1e20\n y o 1 eq 1\n z o -1e20 eq -1e20\nRHS\n r eq 1\nENDATA"[..]).unwrap();
    let run = |values| verify(&model, Solution::dense(values), Tolerances::default());
    let checked = run(vec![1.0, 1.0, 1.0]).unwrap();
    assert_eq!(checked.quality.objective.get(), 1.0);
    assert!(matches!(
        run(vec![1.0, 0.00001, 1.0]),
        Err(VerificationError::RowViolation { .. })
    ));
}

#[test]
fn exact_product_path_rejects_overflow_and_resolves_cancellation() {
    let model = parse(&b"ROWS\n N obj\nCOLUMNS\n x obj 1e308\n y obj -1e308\nENDATA"[..]).unwrap();
    let run = |values| verify(&model, Solution::dense(values), Tolerances::default());
    assert!(matches!(
        run(vec![1e308, 0.0]),
        Err(VerificationError::NumericOverflow { location }) if location == "objective"
    ));
    assert_eq!(
        run(vec![1e308, 1e308]).unwrap().quality.objective.get(),
        0.0
    );
}

#[test]
fn checks_zero_variable_models_with_empty_rows() {
    let model = parse(&b"ROWS\n N obj\n E r\nCOLUMNS\nRHS\n b obj -2\nENDATA"[..]).unwrap();
    assert_eq!(
        verify(&model, Solution::dense(vec![]), Tolerances::default())
            .unwrap()
            .quality
            .objective
            .get(),
        2.0
    );
}
