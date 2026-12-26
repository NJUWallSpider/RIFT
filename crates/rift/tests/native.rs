use rift_core::{
    bounds::ObjectiveSense,
    miplib::SolutionChecker,
    protocol::{MAX_CONTROL_FRAME, PROTOCOL_VERSION, WorkerMessage, WorkerStatus},
};
use std::{
    collections::HashMap,
    fs,
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MIP: &str = "\
NAME NATIVE_MIP
OBJSENSE
 MAX
ROWS
 N OBJ
 G BAND
 L CAP
 E EMPTY
COLUMNS
 m0 'MARKER' 'INTORG'
 z OBJ 3 BAND 2
 y OBJ 4 BAND 1
 m1 'MARKER' 'INTEND'
 x OBJ 1 BAND 1
 x CAP 1
RHS
 rhs OBJ -7 BAND 2
 rhs CAP 1.5
RANGES
 range BAND 2
BOUNDS
 BV b z
 LI b y 0
 UI b y 2
 UP b x 1.5
ENDATA
";

const LP: &str = "\
NAME NATIVE_LP
OBJSENSE MAX
ROWS
 N COST
 G BAND
COLUMNS
 x COST 2 BAND 1
 y COST -1 BAND 1
RHS
 rhs COST -7 BAND 1
RANGES
 range BAND 2
ENDATA
";

const INFEASIBLE: &str = "\
NAME NATIVE_INFEASIBLE
ROWS
 N OBJ
 G MUST
COLUMNS
 x OBJ 1 MUST 1
RHS
 rhs MUST 2
BOUNDS
 BV b x
ENDATA
";

// HiGHS drops the second COVER coefficient at load time.
const TINY_COEFFICIENT: &str = "\
NAME TINY
ROWS
 N OBJ
 G COVER
COLUMNS
 x OBJ 1 COVER 1
 y OBJ 2 COVER 8.9e-16
RHS
 rhs COVER 1
BOUNDS
 BV b y
ENDATA
";

#[test]
#[ignore = "requires compiled native workers and installed SDK libraries"]
fn installed_backends_agree_in_original_model_space() {
    let worker_dir = std::env::var_os("RIFT_WORKER_DIR").map_or_else(
        || {
            Path::new(env!("CARGO_BIN_EXE_rift"))
                .parent()
                .unwrap()
                .to_owned()
        },
        PathBuf::from,
    );
    let backends =
        std::env::var("RIFT_TEST_BACKENDS").unwrap_or_else(|_| "highs,scip,gurobi,copt".into());
    let root = tempfile::tempdir().unwrap();
    for backend in backends.split(',') {
        let worker = worker_dir.join(format!("rift-worker-{backend}"));
        let probe = Command::new(&worker).arg("--probe").output().unwrap();
        assert!(probe.status.success(), "{backend} probe");
        let identity: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
        let library_hash = identity["library_hash"].as_str().unwrap();
        assert!(blake3::Hash::from_hex(library_hash).is_ok(), "{backend}");
        let mismatched = Command::new(&worker)
            .args(["--expected-library-hash", &"0".repeat(64), "--model"])
            .arg(root.path().join("not-loaded.mps"))
            .output()
            .unwrap();
        assert!(!mismatched.status.success(), "{backend}");
        assert!(
            String::from_utf8_lossy(&mismatched.stderr)
                .contains("hash differs from the worker probe"),
            "{backend}"
        );
        for (name, mps, expected, values) in [
            ("integer", MIP, 18.0, &[1.0, 2.0, 0.0][..]),
            ("linear", LP, 13.0, &[3.0, 0.0][..]),
        ] {
            let result = solve(&worker, library_hash, root.path(), name, mps);
            assert_eq!(result.status, WorkerStatus::Optimal, "{backend}/{name}");
            assert_eq!(result.bound, Some(expected), "{backend}/{name}");
            assert_eq!(result.objective, Some(expected), "{backend}/{name}");
            for (actual, expected) in result.values.iter().zip(values) {
                assert!(
                    (actual - expected).abs() <= 1e-6,
                    "{backend}/{name}: {:?}",
                    result.values
                );
            }
            assert_eq!(result.values.len(), values.len(), "{backend}/{name}");
            assert_eq!(result.sense, ObjectiveSense::Maximize);
            assert_eq!(result.offset, 7.0);
        }
        let result = solve(&worker, library_hash, root.path(), "infeasible", INFEASIBLE);
        assert_eq!(result.status, WorkerStatus::Infeasible, "{backend}");
        assert!(result.objective.is_none(), "{backend}");
        if backend == "highs" {
            let lp = TINY_COEFFICIENT.replace("BV b y", "UP b y 1");
            for (name, input) in [("tiny-mip", TINY_COEFFICIENT), ("tiny-lp", lp.as_str())] {
                let result = solve(&worker, library_hash, root.path(), name, input);
                assert_eq!(result.status, WorkerStatus::Optimal, "{name}");
                assert_eq!(result.objective, Some(1.0), "{name}");
                assert_eq!(result.bound, Some(1.0), "{name}");
            }
        }
    }
}

struct NativeResult {
    sense: ObjectiveSense,
    offset: f64,
    status: WorkerStatus,
    bound: Option<f64>,
    values: Vec<f64>,
    objective: Option<f64>,
}

fn solve(worker: &Path, library_hash: &str, root: &Path, name: &str, input: &str) -> NativeResult {
    let path = root.join(format!("{name}.mps"));
    fs::write(&path, input).unwrap();
    let checker = SolutionChecker::new(&path).unwrap();
    let metadata = checker.inspect(|| false).unwrap();
    let candidate = root.join("worker.sol");
    let stderr = root.join("worker.stderr");
    let mut child = Command::new(worker)
        .current_dir(root)
        .args(["--expected-library-hash", library_hash, "--model"])
        .arg(path)
        .args([
            "--time-limit",
            "10",
            "--threads",
            "1",
            "--event-channel",
            "stdout",
        ])
        .stdout(Stdio::piped())
        .stderr(fs::File::create(&stderr).unwrap())
        .spawn()
        .unwrap_or_else(|error| panic!("{}: {error}", worker.display()));
    let mut stream = BufReader::new(child.stdout.take().unwrap());
    let mut version = None;
    let mut status = None;
    let mut bound = None;
    let mut objective = None;
    let mut values = vec![];
    while let Some(message) = frame(&mut stream).unwrap() {
        match message {
            WorkerMessage::Version {
                protocol_version,
                version: native_version,
            } => {
                assert_eq!(protocol_version, PROTOCOL_VERSION);
                assert!(!native_version.is_empty());
                version = Some(native_version);
            }
            WorkerMessage::Incumbent { solution_bytes } => {
                let mut bytes = vec![0_u8; solution_bytes as usize];
                stream.read_exact(&mut bytes).unwrap();
                fs::write(&candidate, &bytes).unwrap();
                let checked = checker
                    .check(&candidate, || false)
                    .unwrap_or_else(|error| panic!("{} {name}: {error}", worker.display()));
                objective = Some(checked.quality.objective.get());
                let text = std::str::from_utf8(&bytes).unwrap();
                let assignments: HashMap<_, f64> = text
                    .lines()
                    .skip(1)
                    .map(|line| {
                        let (column, value) = line.split_once(' ').unwrap();
                        (column, value.parse().unwrap())
                    })
                    .collect();
                values = metadata
                    .column_order
                    .iter()
                    .map(|column| assignments.get(&**column).copied().unwrap_or_default())
                    .collect();
            }
            WorkerMessage::Finished {
                status: native_status,
                bound: native_bound,
                ..
            } => {
                status = Some(native_status);
                bound = native_bound.map(|number| number.get());
            }
            _ => {}
        }
    }
    let exit = child.wait().unwrap();
    assert!(
        exit.success(),
        "{} {name}: {}",
        worker.display(),
        fs::read_to_string(stderr).unwrap()
    );
    eprintln!(
        "{} {name}: {}",
        worker.file_name().unwrap().to_string_lossy(),
        version.as_deref().unwrap_or("?")
    );
    NativeResult {
        sense: metadata.objective_sense,
        offset: metadata.objective_offset,
        status: status.expect("native terminal status"),
        bound,
        values,
        objective,
    }
}

fn frame(stream: &mut impl Read) -> io::Result<Option<WorkerMessage>> {
    let mut length = [0_u8; 4];
    if stream.read(&mut length[..1])? == 0 {
        return Ok(None);
    }
    stream.read_exact(&mut length[1..])?;
    let length = u32::from_be_bytes(length) as usize;
    assert!((1..=MAX_CONTROL_FRAME).contains(&length));
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::other)
}
