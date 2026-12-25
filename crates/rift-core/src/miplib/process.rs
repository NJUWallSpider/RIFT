use super::{VerificationError, checker_error, decode_error};
use serde::de::DeserializeOwned;
use std::{
    env,
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub fn version() -> Result<String, VerificationError> {
    let mut version = String::new();
    invoke(Command::new(executable()?).arg("--version"), || false)?
        .read_to_string(&mut version)
        .map_err(checker_error)?;
    Ok(version.trim().into())
}

pub(super) fn executable() -> Result<PathBuf, VerificationError> {
    if let Some(path) = env::var_os("RIFT_SOLCHECKER_PATH") {
        return std::path::absolute(path).map_err(checker_error);
    }
    bundled_checker()
}

/// Locate this build's checker, independent of runtime configuration overrides.
pub fn bundled_checker() -> Result<PathBuf, VerificationError> {
    let current = env::current_exe().map_err(checker_error)?;
    let sibling = current.with_file_name("rift-solchecker");
    if sibling.is_file() {
        return Ok(sibling);
    }
    // Only a source build can use its Cargo output directory. An extracted
    // package must use its own checker (or the explicit override above).
    if option_env!("RIFT_PACKAGE_BUILD").is_none() {
        let built = Path::new(env!("RIFT_BUILT_SOLCHECKER"));
        if built.is_file() {
            return Ok(built.to_owned());
        }
    }
    Err(checker_error(format!(
        "cannot find {}. Install the matching RIFT release or set RIFT_SOLCHECKER_PATH",
        sibling.display()
    )))
}

pub(super) fn invoke(
    command: &mut Command,
    mut interrupted: impl FnMut() -> bool,
) -> Result<File, VerificationError> {
    if interrupted() {
        return Err(VerificationError::Interrupted);
    }
    let stdout = tempfile::tempfile().map_err(checker_error)?;
    let stderr = tempfile::tempfile().map_err(checker_error)?;
    if let Some(library) = crate::dependencies::library("gmp")
        && let Some(directory) = library.parent()
    {
        let variable = if cfg!(target_os = "macos") {
            "DYLD_LIBRARY_PATH"
        } else {
            "LD_LIBRARY_PATH"
        };
        command.env(variable, directory);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone().map_err(checker_error)?)
        .stderr(stderr.try_clone().map_err(checker_error)?)
        .spawn()
        .map_err(|error| checker_error(format!("start {:?}: {error}", command.get_program())))?;
    let status = loop {
        if interrupted() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(VerificationError::Interrupted);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(5)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(checker_error(error));
            }
        }
    };
    if status.success() {
        return rewind(stdout);
    }

    let mut bytes = Vec::new();
    rewind(stderr)?
        // Rejection receipts carry this text twice in a bounded JSON frame.
        .take(4096)
        .read_to_end(&mut bytes)
        .map_err(checker_error)?;
    let diagnostics = String::from_utf8_lossy(&bytes);
    let diagnostics = diagnostics.trim();
    let diagnostics = if diagnostics.is_empty() {
        status.to_string()
    } else {
        diagnostics.into()
    };
    match status.code() {
        Some(1) => Err(VerificationError::MiplibRejected { diagnostics }),
        Some(2) => Err(decode_error(diagnostics)),
        _ => Err(checker_error(diagnostics)),
    }
}

fn rewind(mut file: File) -> Result<File, VerificationError> {
    use std::io::Seek;
    file.rewind().map_err(checker_error)?;
    Ok(file)
}

pub(super) fn read_json<T: DeserializeOwned>(file: File) -> Result<T, VerificationError> {
    serde_json::from_reader(BufReader::with_capacity(64 * 1024, file))
        .map_err(|error| checker_error(format!("invalid structured response: {error}")))
}
