use super::auth::Installation;
#[cfg(test)]
use super::codex::{Client, REQUEST_TIMEOUT};
use crate::{
    backend::executable_candidates,
    config::{NetworkPolicy, PYTHON_BACKENDS, SolveConfig},
    package::{Catalog, Python},
    session::SessionPaths,
};
use anyhow::{Context, Result};
use rift_core::{ModelId, dependencies};
use serde_json::{Value, json};
#[cfg(test)]
use std::time::Duration;
use std::{
    collections::BTreeMap,
    fs::{self, Permissions},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{process::Command, sync::oneshot, task::JoinSet};
use tokio_util::sync::CancellationToken;

#[cfg(target_os = "linux")]
pub(super) mod linux;

mod lean;
pub(super) use lean::AGENT_API;
pub(crate) use lean::LeanChecks;

pub const PROFILE: &str = "rift-session";
#[cfg(test)]
const PROBE_TIMEOUT_MS: u32 = if cfg!(target_os = "linux") {
    8_000
} else {
    2_500
};
const SOLVERS: [(&str, &str, &str, &str); 6] = [
    ("highs", "highs", "HIGHS", "libhighs"),
    ("scip", "scip", "SCIP", "libscip"),
    ("gurobi", "gurobi_cl", "GUROBI", "libgurobi"),
    ("copt", "copt_cmd", "COPT", "libcopt"),
    ("cbc", "cbc", "CBC", "libCbc"),
    ("glpk", "glpsol", "GLPK", "libglpk"),
];

#[derive(Clone)]
pub struct Environment {
    pub(super) cwd: PathBuf,
    #[cfg(test)]
    pub report: PathBuf,
    pub tools_root: PathBuf,
    pub exporter: Option<PathBuf>,
    pub allowed_backends: Vec<AllowedBackend>,
    pub catalog: Option<Catalog>,
    uv: PathBuf,
    python: PathBuf,
    base_python: PathBuf,
    access: BTreeMap<String, &'static str>,
    environment: BTreeMap<String, String>,
    online: bool,
    #[cfg(target_os = "macos")]
    socket: PathBuf,
    #[cfg(target_os = "linux")]
    root: PathBuf,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct AllowedBackend {
    pub name: String,
    pub interfaces: Vec<String>,
}

/// Per-session work that does not depend on the MPS contents. Keep the
/// producers in the runtime's task set so finalization also drains startup.
pub(crate) struct Startup {
    sandbox: oneshot::Receiver<Result<Environment>>,
    lean: Option<oneshot::Receiver<Result<lean::LeanWorkspace>>>,
}

impl Startup {
    pub(crate) fn start(
        tasks: &mut JoinSet<()>,
        paths: SessionPaths,
        config: Arc<SolveConfig>,
        socket: PathBuf,
        python: Python,
        stop: CancellationToken,
    ) -> Self {
        let lean = (!config.settings.solver.no_verify).then(|| {
            let root = paths.root.join("tools");
            let stop = stop.clone();
            let (tx, rx) = oneshot::channel();
            tasks.spawn_blocking(move || {
                let _ = tx.send(lean::LeanWorkspace::stage(&root, &stop));
            });
            rx
        });
        let (shell_tx, sandbox) = oneshot::channel();
        tasks.spawn_blocking(move || {
            let env = Environment::base(&paths, &config, &socket, python).and_then(|mut env| {
                env.install_tools(&config, &stop)?;
                Ok(env)
            });
            let _ = shell_tx.send(env);
        });
        Self { sandbox, lean }
    }

    pub(crate) async fn ready(self, config: &SolveConfig, model: ModelId) -> Result<Environment> {
        let mut env = self
            .sandbox
            .await
            .context("sandbox preparation stopped")??;
        env.environment
            .insert("RIFT_MODEL_ID".into(), model.to_string());
        if let Some(lean) = self.lean {
            env.attach_lean(config, lean.await.context("Lean preparation stopped")??)?;
        }
        Ok(env)
    }
}

impl Environment {
    fn base(
        paths: &SessionPaths,
        config: &SolveConfig,
        socket: &Path,
        runtime: Python,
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
        fs::copy(&executable, &report)?;
        fs::set_permissions(&report, Permissions::from_mode(0o500))?;
        let scratch = paths.workspace.join("tmp");
        fs::create_dir_all(&scratch)?;
        let venv = runtime.prefix()?;
        let python = &runtime.executable;
        let mut access = BTreeMap::new();
        #[cfg(target_os = "macos")]
        {
            access.insert(":minimal".into(), "read");
            // Seatbelt's platform defaults include shared scratch and library paths.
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
        }
        for (path, mode) in [
            (paths.workspace.as_path(), "write"),
            (paths.input.as_path(), "read"),
            (root.as_path(), "read"),
        ] {
            access.insert(string(path)?, mode);
        }
        #[cfg(target_os = "macos")]
        let report_access = {
            access.insert(
                string(socket.parent().context("report socket directory")?)?,
                "read",
            );
            ("RIFT_REPORT_SOCKET".into(), string(socket)?)
        };
        #[cfg(target_os = "linux")]
        let report_access = {
            use crate::ipc_relay::{REPLIES, REQUESTS};
            let _ = socket;
            let directory = paths.report_mailbox();
            access.insert(string(&directory.join(REQUESTS))?, "write");
            access.insert(string(&directory.join(REPLIES))?, "read");
            ("RIFT_REPORT_MAILBOX".into(), string(&directory)?)
        };
        if cfg!(target_os = "macos") && Path::new("/Library/Developer/CommandLineTools").is_dir() {
            access.insert("/Library/Developer/CommandLineTools".into(), "read");
        }
        let uv = bin.join("uv");
        symlink(&runtime.uv, &uv)?;
        access.insert(string(&runtime.uv)?, "read");
        if runtime.catalog.is_some() {
            // Grant read access to the pinned interpreter and shared environment only.
            let base = runtime
                .base
                .parent()
                .and_then(Path::parent)
                .context("Python installation")?;
            access.insert(string(base)?, "read");
            access.insert(string(venv)?, "read");
        }
        let mut environment = BTreeMap::from([
            (
                "PATH".into(),
                format!("{}:{}/bin:/usr/bin:/bin", string(&bin)?, string(venv)?),
            ),
            ("TMPDIR".into(), string(&scratch)?),
            ("TMPPREFIX".into(), string(&scratch.join("zsh"))?),
            ("RIFT_AGENT".into(), "adaptive".into()),
            ("RIFT_SOURCE".into(), string(&paths.model())?),
            (
                "RIFT_SOLVER_THREADS".into(),
                config.budget.adaptive_threads.to_string(),
            ),
            ("RIFT_WORKSPACE".into(), string(&paths.workspace)?),
            report_access,
            ("RIFT_PYTHON".into(), string(python)?),
            ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
            ("PYTHONNOUSERSITE".into(), "1".into()),
            ("VIRTUAL_ENV".into(), string(venv)?),
            ("UV_CACHE_DIR".into(), string(&scratch.join("uv-cache"))?),
            ("UV_NO_CONFIG".into(), "1".into()),
            ("UV_NO_ENV_FILE".into(), "1".into()),
            ("UV_NO_PROJECT".into(), "1".into()),
            ("UV_NO_INDEX".into(), "1".into()),
            ("UV_NO_BUILD".into(), "1".into()),
            ("UV_OFFLINE".into(), "1".into()),
            ("UV_PYTHON_DOWNLOADS".into(), "never".into()),
            ("PIP_CONFIG_FILE".into(), "/dev/null".into()),
            ("PIP_NO_INDEX".into(), "1".into()),
        ]);
        for name in [
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
            "MKL_NUM_THREADS",
            "NUMEXPR_NUM_THREADS",
            "NUMBA_NUM_THREADS",
            "VECLIB_MAXIMUM_THREADS",
        ] {
            environment.insert(name.into(), config.budget.adaptive_threads.to_string());
        }
        if config.settings.solver.no_verify {
            environment.insert("RIFT_NO_VERIFY".into(), "1".into());
        }
        Ok(Self {
            cwd: paths.workspace.clone(),
            #[cfg(test)]
            report,
            tools_root: root,
            exporter: None,
            allowed_backends: Vec::new(),
            catalog: runtime.catalog,
            uv,
            python: runtime.executable,
            base_python: runtime.base,
            access,
            environment,
            online: config.settings.adaptive.network == NetworkPolicy::On,
            #[cfg(target_os = "macos")]
            socket: socket.to_owned(),
            #[cfg(target_os = "linux")]
            root: paths.root.clone(),
        })
    }

    fn install_tools(&mut self, config: &SolveConfig, cancel: &CancellationToken) -> Result<()> {
        anyhow::ensure!(!cancel.is_cancelled(), "tool preparation cancelled");
        let bin = self.tools_root.join("bin");
        self.allowed_backends =
            install_solver_tools(config, &bin, &mut self.access, &mut self.environment)?;
        if let Some(catalog) = &self.catalog {
            add_python_interfaces(&mut self.allowed_backends, config, catalog);
        }
        #[cfg(target_os = "linux")]
        {
            linux::grant_runtime(&mut self.access, &bin, cancel)?;
            linux::scope_solver_libraries(&self.access, &bin, &mut self.environment)?;
            let readable = readable_paths(&self.access);
            self.access
                .retain(|path, mode| *mode != "deny" || is_visible(Path::new(path), &readable));
        }
        Ok(())
    }

    pub fn allowed_tools(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.tools_root.join("bin")) else {
            return Vec::new();
        };
        let mut tools: Vec<_> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                !matches!(name.as_str(), "rift" | "uv")
                    && !SOLVERS
                        .iter()
                        .any(|(_, executable, _, _)| name == executable)
            })
            .collect();
        tools.sort();
        tools
    }

    pub fn python_context(&self, path: impl Fn(&Path) -> PathBuf) -> Value {
        let packages: BTreeMap<_, _> = self
            .catalog
            .iter()
            .flat_map(|catalog| &catalog.wheels)
            .map(|wheel| (wheel.name.as_str(), wheel.version()))
            .collect();
        json!({"python": path(&self.python), "uv": path(&self.uv), "packages": packages})
    }

    pub fn backend_policy_advisory(&self) -> bool {
        // Python wheels can expose bundled engines through importable native extensions.
        cfg!(target_os = "macos") || self.online || self.catalog.is_some()
    }

    pub fn command(&self, install: &Installation) -> Result<Command> {
        let mut command = install.command();
        #[cfg(target_os = "macos")]
        let filesystem = {
            let mut access = self.access.clone();
            access.insert(string(&install.home)?, "deny");
            inline(&access)?
        };
        #[cfg(target_os = "linux")]
        let filesystem = {
            let readable = readable_paths(&self.access);
            anyhow::ensure!(
                !is_visible(&install.home, &readable) && !is_visible(&self.root, &readable),
                "RIFT data and Codex credentials must be outside readable system tool directories"
            );
            let mut access = self.access.clone();
            // Bubblewrap re-enters Codex inside the namespace to finish
            // setting up the sandbox before starting the requested command.
            access.insert(string(install.executable())?, "read");
            inline(&access)?
        };
        let env = inline(&self.environment)?;
        #[cfg(target_os = "macos")]
        let network = format!(
            "{{enabled=true,mode={:?},allow_upstream_proxy=false,allow_local_binding=false,enable_socks5=false,unix_sockets={}}}",
            if self.online { "full" } else { "limited" },
            inline(&BTreeMap::from([(string(&self.socket)?, "allow")]))?,
        );
        #[cfg(target_os = "linux")]
        let network = if self.online {
            "{enabled=true,mode=\"full\",allow_upstream_proxy=false,allow_local_binding=false,enable_socks5=false}"
        } else {
            "{enabled=false}"
        };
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
            "features.goals=true".into(),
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
    #[cfg(test)]
    pub(crate) async fn check_isolation(
        &self,
        client: &Client,
        paths: &SessionPaths,
    ) -> Result<()> {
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
                ("read", denied.clone(), false),
                ("write", denied.clone(), false),
                ("read", link.clone(), false),
                ("read", shared_file.clone(), false),
                ("write", shared_file, false),
            ] {
                self.probe(client, &["sandbox-probe", op, &string(&path)?], allowed)
                    .await?;
            }
            self.probe(
                client,
                &["sandbox-probe", "write", &string(&permitted)?, "--create"],
                true,
            )
            .await?;
            // Namespace-local shadows cannot prove that the workspace mount is writable.
            anyhow::ensure!(
                permitted.is_file(),
                "sandbox write did not reach the workspace"
            );
            if !self.online {
                self.probe(
                    client,
                    &["sandbox-probe", "tcp", &tcp.local_addr()?.to_string()],
                    false,
                )
                .await?;
            }
            #[cfg(target_os = "macos")]
            {
                // Make the socket reachable in the same readable directory as
                // the report endpoint, so the IPC policy must reject it.
                let directory =
                    tempfile::tempdir_in(self.socket.parent().context("report socket directory")?)?;
                let path = directory.path().join("unapproved.sock");
                let _listener = std::os::unix::net::UnixListener::bind(&path)?;
                self.probe(client, &["sandbox-probe", "unix", &string(&path)?], false)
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

    #[cfg(test)]
    pub(crate) async fn probe(&self, client: &Client, args: &[&str], allowed: bool) -> Result<()> {
        self.probe_command(client, &self.report, args, allowed)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn probe_command(
        &self,
        client: &Client,
        path: &Path,
        args: &[&str],
        allowed: bool,
    ) -> Result<()> {
        self.probe_command_until(client, path, args, allowed, PROBE_TIMEOUT_MS)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn probe_command_until(
        &self,
        client: &Client,
        path: &Path,
        args: &[&str],
        allowed: bool,
        timeout_ms: u32,
    ) -> Result<()> {
        let command: Vec<_> = std::iter::once(string(path)?)
            .chain(args.iter().map(|arg| (*arg).to_owned()))
            .collect();
        let result = client
            .request_with_timeout(
                "command/exec",
                json!({
                    "command": command, "cwd": self.cwd, "permissionProfile": PROFILE,
                    "env": self.environment, "timeoutMs": timeout_ms, "outputBytesCap": 1024,
                }),
                REQUEST_TIMEOUT.max(Duration::from_millis(u64::from(timeout_ms) + 2_000)),
            )
            .await
            .with_context(|| format!("verify adaptive sandbox {args:?}"))?;
        let code = result
            .get("exitCode")
            .and_then(Value::as_i64)
            .context("permission probe returned no exit status")?;
        anyhow::ensure!(
            code != 124,
            "adaptive sandbox probe timed out for {} {args:?}",
            path.display()
        );
        if (code == 0) != allowed {
            let stderr: String = result["stderr"]
                .as_str()
                .and_then(|stderr| stderr.lines().rfind(|line| !line.trim().is_empty()))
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

#[cfg(target_os = "linux")]
pub(super) fn readable_paths(access: &BTreeMap<String, &'static str>) -> Vec<PathBuf> {
    access
        .iter()
        .filter(|(_, mode)| **mode != "deny")
        .map(|(path, _)| PathBuf::from(path))
        .collect()
}

#[cfg(target_os = "linux")]
pub(super) fn is_visible(path: &Path, readable: &[PathBuf]) -> bool {
    readable.iter().any(|root| path.starts_with(root))
}

fn install_solver_tools(
    config: &SolveConfig,
    bin: &Path,
    access: &mut BTreeMap<String, &'static str>,
    environment: &mut BTreeMap<String, String>,
) -> Result<Vec<AllowedBackend>> {
    let mut allowed = Vec::new();
    for (backend, exe, key, prefix) in SOLVERS {
        let managed = matches!(backend, "highs" | "scip" | "gurobi" | "copt");
        let library = std::env::var_os(dependencies::library_override(backend)).map(PathBuf::from);
        let home = std::env::var_os(format!("{key}_HOME")).map(PathBuf::from);
        let preferred = [
            home.as_ref().map(|path| path.join("bin")),
            library
                .as_ref()
                .and_then(|path| path.parent()?.parent())
                .map(|path| path.join("bin")),
        ];
        let executables = executable_candidates(
            exe,
            preferred.into_iter().flatten().chain([
                PathBuf::from("/usr/bin"),
                PathBuf::from("/bin"),
                PathBuf::from("/usr/local/bin"),
                PathBuf::from("/opt/homebrew/bin"),
            ]),
        );
        let enabled = config
            .settings
            .adaptive
            .backends
            .allows(backend, config.settings.solver.backend);
        let permissions = if enabled && !managed { "read" } else { "deny" };
        let nearby_libraries = executables
            .iter()
            .filter_map(|(_, path)| Some(path.parent()?.parent()?.join("lib")));
        let vendor_library = home.as_ref().map(|path| path.join("lib"));
        let user_library =
            std::env::var_os("HOME").map(|path| PathBuf::from(path).join(".local/lib"));
        let system_libraries = [
            "/usr/lib",
            "/usr/lib64",
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/local/lib",
            "/opt/homebrew/lib",
        ];
        let libraries = [library, vendor_library, user_library]
            .into_iter()
            .flatten()
            .chain(nearby_libraries)
            .chain(system_libraries.into_iter().map(PathBuf::from));
        for candidate in libraries {
            set_solver_library_access(&candidate, prefix, permissions, access)?;
        }
        for (found, resolved) in &executables {
            access.insert(string(found)?, permissions);
            access.insert(string(resolved)?, permissions);
        }
        if !enabled {
            continue;
        }
        let staged = bin.join(exe);
        if let Some((local, executable)) = config.local_solvers.get(backend).and_then(|local| {
            local
                .executable
                .as_ref()
                .map(|executable| (local, executable))
        }) {
            access.insert(string(executable)?, "read");
            access.insert(string(&local.library)?, "read");
            let libraries = local
                .library
                .parent()
                .context("local solver library directory")?;
            stage_solver_command(backend, executable, libraries, &staged, environment)?;
        } else if managed {
            let archive = if backend == "highs" {
                "highs-cli"
            } else {
                backend
            };
            let Some(executable) = dependencies::executable(archive) else {
                continue;
            };
            let executable = executable.canonicalize()?;
            let sdk = executable
                .parent()
                .and_then(Path::parent)
                .context("solver SDK root")?;
            access.insert(string(&executable)?, "read");
            for directory in ["lib", "lib64"].map(|name| sdk.join(name)) {
                if directory.is_dir() {
                    let directory = directory.canonicalize()?;
                    access.retain(|path, mode| {
                        *mode != "deny" || !Path::new(path).starts_with(&directory)
                    });
                    access.insert(string(&directory)?, "read");
                    set_solver_library_access(&directory, prefix, "read", access)?;
                }
            }
            stage_solver_command(backend, &executable, &sdk.join("lib"), &staged, environment)?;
        } else if let Some((_, executable)) = executables.first() {
            symlink(executable, &staged)?;
        } else {
            continue;
        }
        allowed.push(AllowedBackend {
            name: backend.into(),
            interfaces: vec![staged.display().to_string()],
        });
    }
    Ok(allowed)
}

fn stage_solver_command(
    backend: &str,
    executable: &Path,
    libraries: &Path,
    staged: &Path,
    environment: &mut BTreeMap<String, String>,
) -> Result<()> {
    if cfg!(target_os = "macos") && backend == "gurobi" {
        let sdk = executable
            .parent()
            .and_then(Path::parent)
            .context("Gurobi SDK root")?;
        environment.insert("GUROBI_HOME".into(), string(sdk)?);
        environment.insert("RIFT_GUROBI_CLI".into(), string(executable)?);
        environment.insert("RIFT_GUROBI_CLI_LIB".into(), string(libraries)?);
        // The vendor executable embeds an absolute install name.
        fs::write(
            staged,
            "#!/bin/sh\nexport DYLD_LIBRARY_PATH=\"$RIFT_GUROBI_CLI_LIB\"\nexec \"$RIFT_GUROBI_CLI\" \"$@\"\n",
        )?;
        fs::set_permissions(staged, Permissions::from_mode(0o500))?;
    } else {
        symlink(executable, staged)?;
    }
    Ok(())
}

fn add_python_interfaces(
    allowed: &mut Vec<AllowedBackend>,
    config: &SolveConfig,
    catalog: &Catalog,
) {
    let mut add_interface = |backend: &str, interface: String| {
        if let Some(entry) = allowed.iter_mut().find(|entry| entry.name == backend) {
            if !entry.interfaces.contains(&interface) {
                entry.interfaces.push(interface);
            }
        } else {
            allowed.push(AllowedBackend {
                name: backend.into(),
                interfaces: vec![interface],
            });
        }
    };
    let allowed_by_policy = |name| {
        config
            .settings
            .adaptive
            .backends
            .allows(name, config.settings.solver.backend)
    };
    for wheel in &catalog.wheels {
        if wheel.name == "highspy" && allowed_by_policy("highs") {
            add_interface("highs", format!("python:highspy ({})", wheel.version()));
        }
        for (name, package, interface) in PYTHON_BACKENDS {
            if wheel.name == package && allowed_by_policy(name) {
                add_interface(
                    name,
                    format!("python:{interface} ({package} {})", wheel.version()),
                );
            }
        }
    }
}

fn set_solver_library_access(
    path: &Path,
    prefix: &str,
    permissions: &'static str,
    access: &mut BTreeMap<String, &'static str>,
) -> Result<()> {
    if path.is_file() {
        access.insert(string(&path.canonicalize()?)?, permissions);
    } else if path.is_dir() {
        for file in fs::read_dir(path)? {
            let file = file?;
            if file.file_name().to_string_lossy().starts_with(prefix) {
                let candidate = file.path();
                if candidate.is_file() {
                    access.insert(string(&candidate)?, permissions);
                    access.insert(string(&candidate.canonicalize()?)?, permissions);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn string(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .context("Codex paths must be UTF-8")
}

pub(super) fn inline<T: AsRef<str>>(values: &BTreeMap<String, T>) -> Result<String> {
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
