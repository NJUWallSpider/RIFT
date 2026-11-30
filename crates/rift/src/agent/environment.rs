use super::{auth::Installation, codex::Client};
use crate::{
    backend::find_executable,
    config::{BackendPolicy, NetworkPolicy, PackagePolicy, SolveConfig},
    session::SessionPaths,
};
use anyhow::{Context, Result};
use rift_core::ModelId;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, Permissions},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub const PROFILE: &str = "rift-session";
const SOLVERS: [(&str, &str, &str); 6] = [
    ("highs", "highs", "HIGHS"),
    ("scip", "scip", "SCIP"),
    ("gurobi", "gurobi_cl", "GUROBI"),
    ("copt", "copt_cmd", "COPT"),
    ("cbc", "cbc", "CBC"),
    ("glpk", "glpsol", "GLPK"),
];

pub struct Environment {
    cwd: PathBuf,
    pub report: PathBuf,
    pub input: PathBuf,
    pub allowed_backends: Vec<String>,
    pub highs_source: Option<PathBuf>,
    pub highs_source_hash: Option<String>,
    pub wheelhouse: Option<PathBuf>,
    access: BTreeMap<String, &'static str>,
    environment: BTreeMap<String, String>,
    online: bool,
    socket: PathBuf,
}

impl Environment {
    pub fn adaptive(
        paths: &SessionPaths,
        config: &SolveConfig,
        model: ModelId,
        socket: &Path,
    ) -> Result<Self> {
        let root = paths.root.join("tools");
        let bin = root.join("bin");
        fs::create_dir_all(&bin)?;
        let report = bin.join("rift");
        let executable = std::env::current_exe()?;
        #[cfg(test)]
        let executable = executable
            .parent()
            .and_then(Path::parent)
            .context("directory containing the test build of rift")?
            .join("rift");
        fs::copy(executable, &report)?;
        fs::set_permissions(&report, Permissions::from_mode(0o500))?;
        let scratch = paths.workspace.join("tmp");
        fs::create_dir_all(&scratch)?;

        let mut access = BTreeMap::from([(":minimal".into(), "read")]);
        // Codex's platform defaults contain shared scratch and library paths.
        // Grant the session's exact directories below these deny entries.
        for denied in [
            "/tmp",
            "/private/tmp",
            "/var/tmp",
            "/private/var/tmp",
            "/Applications",
            "/opt/homebrew/lib",
            "/usr/local/lib",
        ] {
            if Path::new(denied).exists() {
                access.insert(denied.into(), "deny");
            }
        }
        access.insert(string(&paths.root)?, "deny");
        for (path, mode) in [
            (paths.workspace.as_path(), "write"),
            (paths.input.as_path(), "read"),
            (root.as_path(), "read"),
            (socket.parent().context("report socket directory")?, "read"),
        ] {
            access.insert(string(path)?, mode);
        }
        if cfg!(target_os = "macos") && Path::new("/Library/Developer/CommandLineTools").is_dir() {
            access.insert("/Library/Developer/CommandLineTools".into(), "read");
        }
        let mut environment = BTreeMap::from([
            ("PATH".into(), format!("{}:/usr/bin:/bin", string(&bin)?)),
            ("TMPDIR".into(), string(&scratch)?),
            ("RIFT_REPORT_SOCKET".into(), string(socket)?),
            ("RIFT_MODEL_ID".into(), model.to_string()),
            ("PYTHONNOUSERSITE".into(), "1".into()),
            (
                "PYTHONPATH".into(),
                string(&paths.workspace.join(".rift-python"))?,
            ),
            ("PIP_CONFIG_FILE".into(), "/dev/null".into()),
            ("PIP_DISABLE_PIP_VERSION_CHECK".into(), "1".into()),
        ]);
        for name in [
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
            "MKL_NUM_THREADS",
            "NUMEXPR_NUM_THREADS",
        ] {
            environment.insert(name.into(), config.budget.adaptive_threads().to_string());
        }
        let allowed_backends = install_solver_tools(config, &bin, &mut access)?;
        let wheelhouse = install_wheelhouse(config, &root, &mut environment)?;
        let (highs_source, highs_source_hash) = prepare_source(paths, config, &mut access)?;
        Ok(Self {
            cwd: paths.workspace.clone(),
            report,
            input: paths.input.clone(),
            allowed_backends,
            highs_source,
            highs_source_hash,
            wheelhouse,
            access,
            environment,
            online: config.settings.adaptive.network == NetworkPolicy::On,
            socket: socket.to_owned(),
        })
    }

    pub fn command(&self, install: &Installation) -> Result<Command> {
        let mut command = install.command();
        let mut access = self.access.clone();
        access.insert(string(&install.home)?, "deny");
        let filesystem = inline(&access)?;
        let env = inline(&self.environment)?;
        // The managed proxy's limited mode starts with an empty domain
        // allowlist. Its only application socket is the session report channel.
        let network = format!(
            "{{enabled=true,mode={:?},allow_upstream_proxy=false,allow_local_binding=false,enable_socks5=false,unix_sockets={}}}",
            if self.online { "full" } else { "limited" },
            inline(&BTreeMap::from([(string(&self.socket)?, "allow")]))?,
        );
        for override_ in [
            format!("default_permissions={PROFILE:?}"),
            format!("permissions.{PROFILE}={{filesystem={filesystem},network={network}}}"),
            format!("shell_environment_policy={{inherit=\"none\",set={env}}}"),
            "approval_policy=\"never\"".into(),
            format!(
                "web_search={:?}",
                if self.online { "live" } else { "disabled" }
            ),
            "allow_login_shell=false".into(),
            "project_doc_max_bytes=0".into(),
            "mcp_servers={}".into(),
            "features.apps=false".into(),
            "features.hooks=false".into(),
            "features.memories=false".into(),
            "features.multi_agent=false".into(),
            "features.shell_snapshot=false".into(),
            "features.network_proxy=true".into(),
        ] {
            command.arg("-c").arg(override_);
        }
        command.arg("app-server").current_dir(&self.cwd);
        Ok(command)
    }

    /// Run OS probes before entering the adaptive conversation.
    pub async fn check(&self, client: &Client, paths: &SessionPaths) -> Result<()> {
        let permitted = self.cwd.join(".rift-probe-write");
        let denied = paths.root.join(".rift-probe-private");
        let link = self.cwd.join(".rift-probe-link");
        let shared = tempfile::Builder::new()
            .prefix("rift-sandbox-check-")
            .tempdir_in("/tmp")?;
        let shared_file = shared.path().canonicalize()?.join(".rift-probe-private");
        fs::write(&shared_file, b"RIFT shared scratch probe")?;
        fs::write(&denied, "RIFT policy fixture")?;
        symlink(&denied, &link)?;
        let tcp = std::net::TcpListener::bind("127.0.0.1:0")?;
        let check = async {
            for (op, path, allowed) in [
                ("read", paths.model(), true),
                ("write", paths.model(), false),
                ("write", permitted.clone(), true),
                ("read", denied.clone(), false),
                ("write", denied.clone(), false),
                ("read", link.clone(), false),
                ("read", shared_file.clone(), false),
                ("write", shared_file, false),
            ] {
                self.probe(client, &["sandbox-probe", op, &string(&path)?], allowed)
                    .await?;
            }
            if !self.online {
                self.probe(
                    client,
                    &["sandbox-probe", "tcp", &tcp.local_addr()?.to_string()],
                    false,
                )
                .await?;
            }
            self.probe(client, &["status", "--json"], true).await?;
            Ok(())
        }
        .await;
        let _ = fs::remove_file(permitted);
        let _ = fs::remove_file(denied);
        let _ = fs::remove_file(link);
        check
    }

    pub(crate) async fn probe(&self, client: &Client, args: &[&str], allowed: bool) -> Result<()> {
        self.probe_command(client, &self.report, args, allowed)
            .await
    }

    pub(crate) async fn probe_command(
        &self,
        client: &Client,
        path: &Path,
        args: &[&str],
        allowed: bool,
    ) -> Result<()> {
        let command: Vec<_> = std::iter::once(string(path)?)
            .chain(args.iter().map(|arg| (*arg).to_owned()))
            .collect();
        let result = client
            .request(
                "command/exec",
                json!({
                    "command": command, "cwd": self.cwd, "permissionProfile": PROFILE,
                    "env": self.environment, "timeoutMs": 2500, "outputBytesCap": 1024,
                }),
            )
            .await
            .with_context(|| format!("verify adaptive sandbox {args:?}"))?;
        let code = result
            .get("exitCode")
            .and_then(Value::as_i64)
            .context("permission probe returned no exit status")?;
        if (code == 0) != allowed {
            let stderr: String = result["stderr"]
                .as_str()
                .and_then(|stderr| stderr.lines().find(|line| !line.trim().is_empty()))
                .unwrap_or_default()
                .chars()
                .filter(|ch| !ch.is_control())
                .take(240)
                .collect();
            anyhow::bail!(
                "adaptive sandbox failed {} {args:?} with exit {code} {stderr}",
                path.display()
            );
        }
        Ok(())
    }
}

fn install_solver_tools(
    config: &SolveConfig,
    bin: &Path,
    access: &mut BTreeMap<String, &'static str>,
) -> Result<Vec<String>> {
    let mut allowed = Vec::new();
    for (backend, exe, key) in SOLVERS {
        let library = std::env::var_os(format!("RIFT_{key}_LIBRARY")).map(PathBuf::from);
        let home = std::env::var_os(format!("{key}_HOME")).map(PathBuf::from);
        let preferred = [
            home.as_ref().map(|path| path.join("bin")),
            library
                .as_ref()
                .and_then(|path| path.parent()?.parent())
                .map(|path| path.join("bin")),
            std::env::current_exe()?.parent().map(Path::to_path_buf),
        ];
        let Some(path) = find_executable(exe, preferred.into_iter().flatten()) else {
            continue;
        };
        let enabled = match &config.settings.adaptive.backends {
            BackendPolicy::BaselineOnly => config.settings.solver.backend.name() == backend,
            BackendPolicy::Open => matches!(backend, "highs" | "scip" | "cbc" | "glpk"),
            BackendPolicy::All => true,
            BackendPolicy::Allowlist(list) => list.iter().any(|name| name == backend),
        };
        if enabled {
            symlink(&path, bin.join(exe))?;
            access.insert(string(&path)?, "read");
            let directory = path
                .parent()
                .and_then(Path::parent)
                .map(|parent| parent.join("lib"));
            for candidate in [library, directory].into_iter().flatten() {
                grant_solver_library(&candidate, backend, access)?;
            }
            allowed.push(backend.into());
        } else {
            access.insert(string(&path)?, "deny");
            if let Some(path) = library.and_then(|file| file.canonicalize().ok()) {
                access.insert(string(&path)?, "deny");
            }
        }
    }
    Ok(allowed)
}

fn grant_solver_library(
    path: &Path,
    backend: &str,
    access: &mut BTreeMap<String, &'static str>,
) -> Result<()> {
    if path.is_file() {
        access.insert(string(&path.canonicalize()?)?, "read");
    } else if path.is_dir() {
        for file in fs::read_dir(path)? {
            let file = file?;
            if file
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("lib{backend}"))
            {
                let candidate = file.path();
                if candidate.is_file() {
                    access.insert(string(&candidate)?, "read");
                    access.insert(string(&candidate.canonicalize()?)?, "read");
                }
            }
        }
    }
    Ok(())
}

fn install_wheelhouse(
    config: &SolveConfig,
    tools: &Path,
    environment: &mut BTreeMap<String, String>,
) -> Result<Option<PathBuf>> {
    let packages = config.settings.adaptive.packages;
    environment.insert(
        "RIFT_PACKAGE_POLICY".into(),
        match packages {
            PackagePolicy::Disabled => "disabled",
            PackagePolicy::Offline => "offline",
            PackagePolicy::Online => "online",
        }
        .into(),
    );
    if packages == PackagePolicy::Disabled
        || config.settings.adaptive.network != NetworkPolicy::On
        || packages == PackagePolicy::Offline
    {
        environment.insert("PIP_NO_INDEX".into(), "1".into());
    }
    if packages == PackagePolicy::Disabled {
        return Ok(None);
    }
    let candidate = std::env::var_os("RIFT_WHEELHOUSE").map(PathBuf::from);
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    let wheelhouse = tools.join("wheelhouse");
    crate::package::freeze(
        &candidate,
        &wheelhouse,
        &config.settings.adaptive.backends,
        config.settings.solver.backend,
    )?;
    environment.insert("PIP_FIND_LINKS".into(), string(&wheelhouse)?);
    environment.insert("RIFT_PACKAGE_REPOSITORY".into(), string(&wheelhouse)?);
    Ok(Some(wheelhouse))
}

fn prepare_source(
    paths: &SessionPaths,
    config: &SolveConfig,
    access: &mut BTreeMap<String, &'static str>,
) -> Result<(Option<PathBuf>, Option<String>)> {
    if !config.settings.adaptive.highs_source {
        return Ok((None, None));
    }
    let source = std::env::var_os("RIFT_HIGHS_SOURCE")
        .map(PathBuf::from)
        .context("--highs-source needs a HiGHS source tree in RIFT_HIGHS_SOURCE")?;
    let target = paths.root.join("references").join("highs-source");
    fs::create_dir_all(&target)?;
    let mut hash = blake3::Hasher::new();
    copy_source(&source, &source, &target, &mut hash)?;
    access.insert(string(&target)?, "read");
    Ok((Some(target), Some(hash.finalize().to_hex().to_string())))
}

fn copy_source(root: &Path, source: &Path, target: &Path, hash: &mut blake3::Hasher) -> Result<()> {
    let mut files = fs::read_dir(source)?.collect::<std::io::Result<Vec<_>>>()?;
    files.sort_by_key(std::fs::DirEntry::file_name);
    for file in files {
        let meta = file.file_type()?;
        let path = file.path();
        let name = file.file_name();
        if [".git", "build", "_build", ".DS_Store"]
            .iter()
            .any(|skip| name == *skip)
        {
            continue;
        }
        let destination = target.join(path.strip_prefix(root)?);
        if meta.is_dir() {
            fs::create_dir(&destination)?;
            copy_source(root, &path, target, hash)?;
        } else if meta.is_file() {
            let contents = fs::read(&path)?;
            let key = string(path.strip_prefix(root)?)?;
            hash.update(&(key.len() as u64).to_le_bytes());
            hash.update(key.as_bytes());
            hash.update(&(contents.len() as u64).to_le_bytes());
            hash.update(&contents);
            fs::write(&destination, contents)?;
            fs::set_permissions(destination, Permissions::from_mode(0o400))?;
        }
    }
    Ok(())
}

fn string(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .context("Codex paths must be UTF-8")
}

fn inline<T: AsRef<str>>(values: &BTreeMap<String, T>) -> Result<String> {
    let entries = values
        .iter()
        .map(|(key, value)| {
            Ok(format!(
                "{}={}",
                serde_json::to_string(key)?,
                serde_json::to_string(value.as_ref())?
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("{{{}}}", entries.join(",")))
}
