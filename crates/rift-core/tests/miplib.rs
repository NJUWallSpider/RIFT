use flate2::read::MultiGzDecoder;
use rift_core::mps;
use std::{collections::BTreeSet, fs, io::BufReader, path::PathBuf};

/// Run against the official benchmark-v2 list and the extracted benchmark archive.
#[test]
#[ignore = "requires RIFT_MIPLIB_DIR and RIFT_MIPLIB_SET with the official 240 instances"]
fn miplib_2017_benchmark_v2() {
    let root = PathBuf::from(std::env::var_os("RIFT_MIPLIB_DIR").expect("RIFT_MIPLIB_DIR"));
    let list_path = PathBuf::from(std::env::var_os("RIFT_MIPLIB_SET").expect("RIFT_MIPLIB_SET"));
    let list = fs::read_to_string(list_path).unwrap();
    let entries: BTreeSet<_> = list
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(
        entries.len(),
        240,
        "expected the official benchmark-v2 list"
    );
    let mut failures = Vec::new();
    for name in entries {
        let path = root.join(name);
        let model = if name.ends_with(".gz") {
            fs::File::open(&path)
                .map_err(mps::MpsError::from)
                .and_then(|file| mps::parse(BufReader::new(MultiGzDecoder::new(file))))
        } else {
            mps::parse_path(path)
        };
        match model {
            Ok(model) => {
                assert!(!model.columns.is_empty(), "{name}");
                assert!(!model.rows.is_empty(), "{name}");
                assert_eq!(model.objective.len(), model.columns.len(), "{name}");
                assert_eq!(model.matrix.offsets.len(), model.rows.len() + 1, "{name}");
            }
            Err(error) => failures.push(format!("{name}: {error}")),
        }
    }
    assert!(
        failures.is_empty(),
        "failed models\n{}",
        failures.join("\n")
    );
}
