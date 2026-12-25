//! The installation owns only its six programs and its tagged PATH snippet.
//! Runtime data and authentication have a separate lifecycle.
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const BIN: &str = ".local/opt/rift/bin";
const MARKER: &str = ".rift-install";
const PROGRAMS: [&str; 6] = [
    "rift",
    "rift-worker-highs",
    "rift-worker-scip",
    "rift-worker-gurobi",
    "rift-worker-copt",
    "rift-solchecker",
];

const ENTRY: &str = r#"
# >>> RIFT CLI >>>
case ":$PATH:" in
  *":$HOME/.local/opt/rift/bin:"*) ;;
  *) export PATH="$HOME/.local/opt/rift/bin:$PATH" ;;
esac
# <<< RIFT CLI <<<
"#;

fn home() -> Result<PathBuf> {
    let dir = PathBuf::from(env::var_os("HOME").context("set HOME before installing RIFT")?);
    ensure!(dir.is_absolute() && dir.parent().is_some(), "invalid HOME");
    Ok(dir)
}

fn profiles(home: &Path, shell: &str) -> Vec<PathBuf> {
    match shell {
        "zsh" => {
            let dir = env::var_os("ZDOTDIR")
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .unwrap_or_else(|| home.to_owned());
            vec![dir.join(".zshrc")]
        }
        "bash" => {
            // Bash reads only the first existing login file. Never shadow it.
            let login = [".bash_profile", ".bash_login"]
                .map(|name| home.join(name))
                .into_iter()
                .find(|path| path.exists())
                .unwrap_or_else(|| home.join(".profile"));
            vec![home.join(".bashrc"), login]
        }
        _ => vec![],
    }
}

fn update_profile(path: &Path, add: bool) -> Result<()> {
    let mut bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(e.into()),
    };
    let snippet = ENTRY.as_bytes();
    let pos = bytes.windows(snippet.len()).position(|s| s == snippet);
    match (add, pos) {
        (true, None) => bytes.extend_from_slice(snippet),
        (false, Some(i)) => {
            bytes.drain(i..i + snippet.len());
        }
        _ => return Ok(()),
    }
    // Preserve dotfile symlinks, permissions and non-UTF-8 content. Replace
    // the target only after a successful write, even on a nearly full disk.
    let target = match path.canonicalize() {
        Ok(target) => target,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => path.to_owned(),
        Err(e) => return Err(e.into()),
    };
    let mut pending =
        tempfile::NamedTempFile::new_in(target.parent().context("invalid profile path")?)?;
    pending.write_all(&bytes)?;
    if let Ok(metadata) = target.metadata() {
        pending.as_file().set_permissions(metadata.permissions())?;
    }
    pending.persist(target)?;
    println!("Updated {}", path.display());
    Ok(())
}

// Only touch a previous installation identified by this installer's manifest.
// The manifest tracks shell startup files across updates and shell switches.
fn installed_profiles(bin: &Path) -> Result<Option<Vec<PathBuf>>> {
    ensure!(
        !bin.parent().unwrap().is_symlink() && !bin.is_symlink(),
        "expected a directory at {}",
        bin.display()
    );
    if !bin.try_exists()? {
        return Ok(None);
    }
    let marker = bin.join(MARKER);
    ensure!(
        !marker.is_symlink() && marker.is_file(),
        "{} is not a managed RIFT installation. Leaving it unchanged.",
        bin.display()
    );
    Ok(Some(serde_json::from_slice(&fs::read(marker)?)?))
}

pub(super) fn install(no_modify_path: bool, shell: Option<String>) -> Result<()> {
    let home = home()?;
    let bin = home.join(BIN);
    let root = bin.parent().unwrap();
    let mut tracked = installed_profiles(&bin)?.unwrap_or_default();
    let shell = shell.or_else(|| env::var("SHELL").ok()).unwrap_or_default();
    let selected = if no_modify_path {
        vec![]
    } else {
        profiles(&home, shell.rsplit('/').next().unwrap())
    };
    for path in &selected {
        if !tracked.contains(path) {
            tracked.push(path.clone());
        }
    }

    fs::create_dir_all(root)?;
    let stage = tempfile::tempdir_in(root)?;
    let exe = env::current_exe()?;
    for name in PROGRAMS {
        let from = if name == "rift-solchecker" {
            rift_core::miplib::bundled_checker()?
        } else {
            exe.with_file_name(name)
        };
        let dest = stage.path().join(name);
        fs::copy(&from, &dest).with_context(|| format!("copy {}", from.display()))?;
        fs::set_permissions(dest, fs::Permissions::from_mode(0o755))?;
    }
    fs::write(stage.path().join(MARKER), serde_json::to_vec(&tracked)?)?;
    if bin.try_exists()? {
        // Stage everything first, then replace the CLI last. Never replace
        // the whole directory on upgrade, as it may contain unrelated files.
        for name in PROGRAMS.into_iter().rev().chain([MARKER]) {
            fs::rename(stage.path().join(name), bin.join(name))?;
        }
    } else {
        fs::rename(stage.path(), &bin)?;
    }
    println!(
        "Installed RIFT {} in {}",
        env!("CARGO_PKG_VERSION"),
        bin.display()
    );
    for path in &selected {
        update_profile(path, true).with_context(|| {
            format!(
                "could not configure {}. Add {} to PATH manually",
                path.display(),
                bin.display()
            )
        })?;
    }
    if selected.is_empty() {
        println!("Shell files unchanged. Add {} to PATH.", bin.display());
    } else {
        println!(
            "RIFT is ready for future {} sessions.",
            shell.rsplit('/').next().unwrap()
        );
    }
    Ok(())
}

pub(super) fn uninstall() -> Result<()> {
    remove_installation(&home()?.join(BIN))
}

fn remove_installation(bin: &Path) -> Result<()> {
    let Some(tracked) = installed_profiles(bin)? else {
        println!("No managed RIFT installation found.");
        return Ok(());
    };
    for path in tracked {
        update_profile(&path, false).with_context(|| format!("update {}", path.display()))?;
    }
    for name in PROGRAMS.into_iter().rev().chain([MARKER]) {
        match fs::remove_file(bin.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    // Leave directories containing anything else alone.
    for path in [bin, bin.parent().unwrap()] {
        if let Err(e) = fs::remove_dir(path)
            && e.kind() != io::ErrorKind::DirectoryNotEmpty
        {
            return Err(e.into());
        }
    }
    println!("Removed the RIFT CLI. Kept sign-in, configuration, cached tools and runs.");
    println!("Open a new terminal to refresh PATH.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bash_uses_active_login_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path();
        let rc = home.join(".bashrc");
        for name in [".profile", ".bash_login", ".bash_profile"] {
            let login = home.join(name);
            fs::write(&login, "")?;
            assert_eq!(profiles(home, "bash"), [rc.as_path(), login.as_path()]);
        }
        Ok(())
    }

    #[test]
    fn profile_round_trip_keeps_symlinks_and_other_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("dotfile");
        let link = dir.path().join(".zshrc");
        fs::write(&file, b"# \xff")?;
        std::os::unix::fs::symlink(&file, &link)?;
        update_profile(&link, true)?;
        update_profile(&link, true)?;
        fs::OpenOptions::new()
            .append(true)
            .open(&file)?
            .write_all(b"\n# later\n")?;
        update_profile(&link, false)?;
        assert!(link.is_symlink());
        assert_eq!(fs::read(file)?, b"# \xff\n# later\n");
        Ok(())
    }

    #[test]
    fn removal_only_affects_managed_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bin = dir.path().join("fixture/bin");
        fs::create_dir_all(&bin)?;
        fs::write(bin.join("rift"), "unmanaged")?;
        assert!(remove_installation(&bin).is_err());
        assert_eq!(fs::read(bin.join("rift"))?, b"unmanaged");

        let rc = dir.path().join(".bashrc");
        fs::write(&rc, "# keep this\n")?;
        update_profile(&rc, true)?;
        fs::write(bin.join(MARKER), serde_json::to_vec(&[&rc])?)?;
        fs::write(bin.join("rift-solchecker"), "fixture")?;
        fs::write(bin.join("other"), "keep")?;
        remove_installation(&bin)?;
        assert_eq!(fs::read(rc)?, b"# keep this\n");
        assert_eq!(fs::read(bin.join("other"))?, b"keep");
        assert_eq!(fs::read_dir(bin)?.count(), 1);
        Ok(())
    }
}
