use flate2::{Compression, write::GzEncoder};
use rift_core::{
    bounds::ObjectiveSense,
    miplib::{CheckedSolution, SolutionChecker, VerificationError},
};
use std::{fs, io::Write};

const MPS: &str = "\
NAME CHECK
OBJSENSE MAX
ROWS
 N OBJ
 E FIX
COLUMNS
 m0 'MARKER' 'INTORG'
 x OBJ 2
 m1 'MARKER' 'INTEND'
 z OBJ 1 FIX 1
 unused OBJ 0
RHS
 rhs FIX 3 OBJ -7
ENDATA
";

struct Fixture {
    directory: tempfile::TempDir,
    checker: SolutionChecker,
}

impl Fixture {
    fn new(mps: &str, gzip: bool) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory
            .path()
            .join(if gzip { "model.mps.gz" } else { "model.mps" });
        let bytes = if gzip {
            let mut compressed = GzEncoder::new(Vec::new(), Compression::default());
            compressed.write_all(mps.as_bytes()).unwrap();
            compressed.finish().unwrap()
        } else {
            mps.as_bytes().to_owned()
        };
        fs::write(&path, &bytes).unwrap();
        let checker = SolutionChecker::new(&path).unwrap();
        Self { directory, checker }
    }

    fn check(&self, input: &str) -> Result<CheckedSolution, VerificationError> {
        let path = self.directory.path().join("candidate");
        fs::write(&path, input).unwrap();
        self.checker.check(&path, || false)
    }
}

#[test]
fn checker_uses_gzipped_original_maximization_model_and_offset() {
    let fixture = Fixture::new(MPS, true);
    let metadata = fixture.checker.inspect(|| false).unwrap();
    assert_eq!(metadata.objective_sense, ObjectiveSense::Maximize);
    assert_eq!(metadata.objective_offset, 7.0);
    let checked = fixture.check("=obj= 12.000001\nx 1\nz 3\n").unwrap();
    assert_eq!(checked.quality.objective.get(), 12.0);
    assert!(checked.strict);
    assert_eq!(checked.exact_objective, "12");
    let mut sol = Vec::new();
    checked.write_sol(&mut sol, || false).unwrap();
    assert_eq!(sol, b"=obj= 1.2e1\nx 1\nz 3\n");
}

#[test]
fn applies_checker_tolerances_to_the_submitted_values() {
    let fixture = Fixture::new(MPS, false);
    let checked = fixture
        .check("=obj= 11.999987\nx 0.999994\nz 2.999999\n")
        .unwrap();
    assert_eq!(checked.quality.objective.get(), 11.999987);
    assert!(!checked.strict);
    assert_eq!(checked.exact_objective, "11999987/1000000");
    assert_eq!(checked.quality.max_integrality_violation.get(), 0.000006);
    assert_eq!(checked.quality.max_row_violation.get(), 0.000001);

    for (sol, diagnostic) in [
        ("=obj= 12\nx 2\nz 3\n", "Failed bound check"),
        (
            "=obj= 11.99996\nx 0.99998\nz 3\n",
            "Failed integrality check",
        ),
        ("=obj= 12\nx 1\nz 2.99999\n", "Failed check for cons"),
        ("=obj= 15\nx 1\nz 3\n", "Failed objective value check"),
    ] {
        assert!(matches!(
            fixture.check(sol),
            Err(VerificationError::MiplibRejected { diagnostics }) if diagnostics.contains(diagnostic)
        ));
    }
}

#[test]
fn rejects_malformed_or_non_sol_data() {
    let fixture = Fixture::new(MPS, false);
    for sol in [
        "=obj= 12\nx 1\nz nan\n",
        "=obj= 12\nx 1\nz 3\nunknown 0\n",
        "=obj= 12\nx 1\nz 3\nz 3\n",
        "x 1\nz 3\n",
        "=infeas=\n",
        r#"{"format":"dense","values":[1,3,0]}"#,
    ] {
        assert!(matches!(
            fixture.check(sol),
            Err(VerificationError::Decode { .. })
        ));
    }
}
