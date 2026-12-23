use super::{SOLVERS, string};
use anyhow::{Context, Result, ensure};
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    collections::{BTreeMap, BTreeSet},
    env::consts::ARCH,
    fs,
    io::{Read, Seek, Write},
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

const OBSERVER_COMMANDS: &[&str] = &[
    "awk",
    "basename",
    "bash",
    "cat",
    "cmp",
    "cut",
    "dash",
    "date",
    "diff",
    "dirname",
    "du",
    "env",
    "expr",
    "false",
    "file",
    "find",
    "grep",
    "head",
    "ls",
    "od",
    "paste",
    "printf",
    "ps",
    "pwd",
    "python3",
    "readlink",
    "realpath",
    "rg",
    "sed",
    "seq",
    "sh",
    "sha256sum",
    "sort",
    "stat",
    "tail",
    "test",
    "tr",
    "true",
    "uname",
    "uniq",
    "wc",
    "which",
    "xargs",
];

const COMMANDS: &[&str] = &[
    "ar",
    "as",
    "awk",
    "basename",
    "bash",
    "bzip2",
    "c++",
    "cat",
    "cc",
    "chmod",
    "clang",
    "clang++",
    "cmake",
    "cmp",
    "cp",
    "ctest",
    "curl",
    "cut",
    "dash",
    "date",
    "df",
    "diff",
    "dirname",
    "du",
    "env",
    "expr",
    "false",
    "file",
    "find",
    "g++",
    "gcc",
    "git",
    "grep",
    "gzip",
    "head",
    "ld",
    "ln",
    "ls",
    "make",
    "mkdir",
    "mktemp",
    "mv",
    "ninja",
    "nm",
    "objcopy",
    "objdump",
    "od",
    "paste",
    "patch",
    "pkg-config",
    "printf",
    "ps",
    "pwd",
    "python3",
    "ranlib",
    "readlink",
    "realpath",
    "rg",
    "rm",
    "rmdir",
    "sed",
    "seq",
    "sh",
    "sha256sum",
    "sleep",
    "sort",
    "split",
    "stat",
    "strip",
    "tail",
    "tar",
    "tee",
    "test",
    "timeout",
    "touch",
    "tr",
    "true",
    "uname",
    "uniq",
    "unzip",
    "wc",
    "wget",
    "which",
    "xargs",
    "xz",
    "zip",
];

const SYSTEM_DATA: &[&str] = &[
    "/etc/group",
    "/etc/hosts",
    "/etc/ld.so.cache",
    "/etc/localtime",
    "/etc/nsswitch.conf",
    "/etc/passwd",
    "/etc/resolv.conf",
    "/etc/services",
    "/etc/ssl/certs",
    "/usr/include",
    "/usr/lib/locale",
    "/usr/share/git-core",
    "/usr/share/locale",
    "/usr/share/pkgconfig",
    "/usr/share/zoneinfo",
];

const LINKER_FILES: &[&str] = &[
    "Scrt1.o",
    "crt1.o",
    "crti.o",
    "crtn.o",
    "gcrt1.o",
    "rcrt1.o",
    "libc.a",
    "libc.so",
    "libc.so.6",
    "libc_nonshared.a",
    "libdl.a",
    "libdl.so.2",
    "libgcc_s.so.1",
    "libm.a",
    "libm.so",
    "libm.so.6",
    "libmvec.so.1",
    "libpthread.a",
    "libpthread.so.0",
    "libresolv.so.2",
    "librt.a",
    "librt.so.1",
    "libstdc++.so.6",
    "libutil.a",
    "libutil.so.1",
    "ld-linux-aarch64.so.1",
    "ld-linux-x86-64.so.2",
    "ld-musl-aarch64.so.1",
    "ld-musl-x86_64.so.1",
];

const COMPILER_WRAPPER: &str = r#"
#!/bin/sh
name=${0##*/}
compiler=/usr/bin/$name
[ -x "$compiler" ] || compiler=/bin/$name
for arg do
    case "$arg" in
        -c|-E|-S|-M|-MM|-fsyntax-only) exec "$compiler" "$@" ;;
    esac
done
bin=${0%/*}
exec "$compiler" "-L${bin%/*}/linker" "$@"
"#;

// Inspect the staged executables first, then restrict each SDK's loader path to
// its own CLI. In particular, OR-Tools ships a different build of libhighs.
pub(super) fn scope_solver_libraries(
    access: &BTreeMap<String, &'static str>,
    bin: &Path,
    environment: &mut BTreeMap<String, String>,
) -> Result<()> {
    for (_, command, key, prefix) in SOLVERS {
        let staged = bin.join(command);
        if !staged.is_symlink() {
            continue;
        }
        let directories: BTreeSet<_> = access
            .iter()
            .filter(|(_, mode)| **mode == "read")
            .map(|(path, _)| Path::new(path))
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix))
                    && path.is_file()
            })
            .filter_map(Path::parent)
            .collect();
        if directories.is_empty() {
            continue;
        }
        let path = std::env::join_paths(directories)?;
        environment.insert(format!("RIFT_{key}_CLI_LIB"), string(Path::new(&path))?);
        environment.insert(format!("RIFT_{key}_CLI"), string(&fs::read_link(&staged)?)?);
        let mut wrapper = tempfile::NamedTempFile::new_in(bin)?;
        writeln!(
            wrapper,
            "#!/bin/sh\nexport LD_LIBRARY_PATH=\"$RIFT_{key}_CLI_LIB\"\nexec \"$RIFT_{key}_CLI\" \"$@\""
        )?;
        wrapper
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o500))?;
        wrapper.persist(staged)?;
    }
    Ok(())
}

pub(super) fn grant_runtime(
    access: &mut BTreeMap<String, &'static str>,
    staged_bin: &Path,
    cancel: &CancellationToken,
) -> Result<()> {
    grant_commands(access, COMMANDS, Some(staged_bin), true, cancel)
}

pub(in crate::agent) fn grant_observer_runtime(
    access: &mut BTreeMap<String, &'static str>,
    cancel: &CancellationToken,
) -> Result<()> {
    grant_commands(access, OBSERVER_COMMANDS, None, false, cancel)
}

fn grant_commands(
    access: &mut BTreeMap<String, &'static str>,
    commands: &[&str],
    staged_bin: Option<&Path>,
    include_toolchain: bool,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut dynamic_inputs = BTreeSet::new();
    let multiarch = format!("{ARCH}-linux-gnu");
    let target_tools = Path::new("/usr").join(&multiarch).join("bin");
    let usr_bin = Path::new("/usr/bin");
    let bin = Path::new("/bin");
    let bin_commands = if bin.canonicalize().as_deref().ok() == Some(usr_bin) {
        // Keep the conventional interpreter paths used by scripts on merged /usr.
        &["bash", "dash", "sh"][..]
    } else {
        commands
    };
    for (directory, list) in [
        (usr_bin, commands),
        (bin, bin_commands),
        (&target_tools, commands),
    ] {
        for name in list {
            let path = directory.join(name);
            let Some(real) = grant(access, &path)? else {
                continue;
            };
            if *name == "python3" {
                grant_python(access, &real, &mut dynamic_inputs)?;
            }
            if include_toolchain
                && matches!(*name, "clang" | "clang++")
                && let Some(prefix) = real.parent().and_then(Path::parent)
            {
                grant(access, &prefix.join("lib/clang"))?;
                grant(access, &prefix.join("lib64/clang"))?;
            }
            dynamic_inputs.insert(real);
        }
    }
    if include_toolchain {
        // GCC invokes the target-prefixed assembler and linker directly. Some
        // distro aliases point through a second symlink before the final binary.
        for tool in [
            "ar", "as", "ld", "nm", "objcopy", "objdump", "ranlib", "strip",
        ] {
            let path = usr_bin.join(format!("{multiarch}-{tool}"));
            if let Some(real) = grant(access, &path)? {
                dynamic_inputs.insert(real);
            }
        }
    }
    if let Some(staged_bin) = staged_bin {
        for entry in fs::read_dir(staged_bin)? {
            let entry = entry?;
            dynamic_inputs.insert(entry.path().canonicalize()?);
        }
    }
    for path in SYSTEM_DATA {
        grant(access, Path::new(path))?;
    }
    let mut scripts = BTreeMap::new();
    for prefix in ["/lib", "/lib64", "/usr/lib", "/usr/lib64"] {
        let root = Path::new(prefix);
        for directory in [root.to_path_buf(), root.join(&multiarch)] {
            for name in LINKER_FILES {
                if let Some(real) = grant(access, &directory.join(name))?
                    && matches!(*name, "libc.so" | "libm.so")
                {
                    scripts.entry(*name).or_insert(real);
                }
            }
        }
    }
    if include_toolchain {
        grant_compiler_resources(access, &mut dynamic_inputs)?;
    }
    grant_dynamic_libraries(access, dynamic_inputs, cancel)?;
    if let Some(staged_bin) = staged_bin {
        let tools = staged_bin.parent().context("directory containing tools")?;
        install_linker_scripts(access, staged_bin, &tools.join("linker"), scripts)?;
    }
    Ok(())
}

fn grant(access: &mut BTreeMap<String, &'static str>, path: &Path) -> Result<Option<PathBuf>> {
    let canonical = match path.canonicalize() {
        Ok(canonical) => canonical,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
    };
    access.entry(string(path)?).or_insert("read");
    access.entry(string(&canonical)?).or_insert("read");
    Ok(Some(canonical))
}

fn install_linker_scripts(
    access: &mut BTreeMap<String, &'static str>,
    bin: &Path,
    output: &Path,
    scripts: BTreeMap<&str, PathBuf>,
) -> Result<()> {
    for (name, path) in scripts {
        let bytes = fs::read(path)?;
        let Ok(script) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if !script.trim_start().starts_with("/* GNU ld script") {
            continue;
        }
        // Codex canonicalizes mount paths. Retarget the distro's linker
        // scripts to those mounts without opening the rest of /lib or /usr/lib.
        let delimiter =
            |ch: char| ch.is_ascii_whitespace() || matches!(ch, '(' | ')' | '"' | ',' | ';');
        let mut rewritten = String::with_capacity(script.len());
        for fragment in script.split_inclusive(delimiter) {
            let token = fragment.trim_end_matches(delimiter);
            let path = Path::new(token);
            if path.is_absolute()
                && path.is_file()
                && let Some(canonical) = grant(access, path)?
            {
                rewritten.push_str(&string(&canonical)?);
                rewritten.push_str(&fragment[token.len()..]);
            } else {
                rewritten.push_str(fragment);
            }
        }
        if rewritten != script {
            fs::create_dir_all(output)?;
            fs::write(output.join(name), rewritten)?;
        }
    }
    if output.is_dir() {
        // The driver's default search directories precede LIBRARY_PATH.
        // Stage the usual compiler names with an explicit linker search path.
        for name in ["cc", "c++", "gcc", "g++", "clang", "clang++"] {
            if ["/usr/bin", "/bin"]
                .iter()
                .any(|directory| Path::new(directory).join(name).is_file())
            {
                let script = bin.join(name);
                fs::write(&script, COMPILER_WRAPPER.trim_start())?;
                fs::set_permissions(&script, fs::Permissions::from_mode(0o500))?;
            }
        }
    }
    Ok(())
}

fn grant_python(
    access: &mut BTreeMap<String, &'static str>,
    python: &Path,
    dynamic_inputs: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let Some(name) = python.file_name().and_then(|part| part.to_str()) else {
        return Ok(());
    };
    let Some(minor) = name.strip_prefix("python3.") else {
        return Ok(());
    };
    if minor.parse::<u16>().is_err() {
        return Ok(());
    }
    for lib in ["/usr/lib", "/usr/lib64", "/lib", "/usr/local/lib"] {
        let path = Path::new(lib).join(name);
        let Some(root) = grant(access, &path)? else {
            continue;
        };
        for name in ["dist-packages", "site-packages"] {
            let packages = root.join(name);
            if packages.exists() {
                access.insert(string(&packages)?, "deny");
            }
        }
        let modules = root.join("lib-dynload");
        if modules.is_dir() {
            for entry in fs::read_dir(modules)? {
                let file = entry?.path();
                if file.extension().is_some_and(|extension| extension == "so") {
                    dynamic_inputs.insert(file.canonicalize()?);
                }
            }
        }
    }
    Ok(())
}

fn grant_compiler_resources(
    access: &mut BTreeMap<String, &'static str>,
    dynamic_inputs: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let architecture = format!("{ARCH}-");
    for lib in ["/usr/lib", "/usr/libexec", "/usr/lib64"] {
        let gcc = Path::new(lib).join("gcc");
        if !gcc.is_dir() {
            continue;
        }
        for entry in fs::read_dir(gcc)? {
            let target = entry?.path();
            let name = target.file_name().and_then(|part| part.to_str());
            if !target.is_dir() || !name.is_some_and(|name| name.starts_with(&architecture)) {
                continue;
            }
            grant(access, &target)?;
            for entry in fs::read_dir(target)? {
                let version = entry?.path();
                for name in [
                    "cc1",
                    "cc1plus",
                    "collect2",
                    "lto1",
                    "lto-wrapper",
                    "liblto_plugin.so",
                ] {
                    let path = version.join(name);
                    if path.is_file() {
                        dynamic_inputs.insert(path.canonicalize()?);
                    }
                }
            }
        }
    }
    let share = Path::new("/usr/share");
    if !share.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(share)? {
        let path = entry?.path();
        let versioned_cmake = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("cmake-"))
            .is_some_and(|version| version.split('.').all(|part| part.parse::<u16>().is_ok()));
        if versioned_cmake && path.is_dir() {
            grant(access, &path)?;
        }
    }
    Ok(())
}

fn grant_dynamic_libraries(
    access: &mut BTreeMap<String, &'static str>,
    binaries: BTreeSet<PathBuf>,
    cancel: &CancellationToken,
) -> Result<()> {
    let ldd = Path::new("/usr/bin/ldd");
    if !ldd.is_file() {
        return Ok(());
    }
    ensure!(
        !cancel.is_cancelled(),
        "adaptive tool discovery was cancelled"
    );
    let mut output = tempfile::tempfile()?;
    // Inspect installed tools and the toolchains they depend on. Only absolute
    // file paths from the loader report become readable, never their parent dirs.
    let mut child = Command::new(ldd)
        .args(binaries)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("inspect system tool library dependencies")?;
    let started = Instant::now();
    while child.try_wait()?.is_none() {
        if cancel.is_cancelled() || started.elapsed() >= Duration::from_secs(5) {
            if let Some(group) = Pid::from_raw(child.id() as i32) {
                let _ = kill_process_group(group, Signal::KILL);
            }
            let _ = child.wait();
            anyhow::bail!("adaptive tool dependency discovery was interrupted");
        }
        thread::sleep(Duration::from_millis(10));
    }
    output.rewind()?;
    let mut text = String::new();
    output.take(2 << 20).read_to_string(&mut text)?;
    for line in text.lines() {
        // ldd prints either a loader path or a SONAME followed by "=> /path".
        let path = line
            .split_once(" => ")
            .map_or(line.trim(), |(_, target)| target)
            .rsplit_once(" (0x")
            .map(|(path, _)| Path::new(path));
        if let Some(path) = path
            && path.is_absolute()
            && path.metadata().is_ok_and(|metadata| metadata.is_file())
        {
            grant(access, path)?;
        }
    }
    Ok(())
}
