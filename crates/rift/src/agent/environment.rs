use super::auth::Installation;
#[cfg(test)]
use super::codex::{Client, REQUEST_TIMEOUT};
use crate::{
    backend::executable_candidates,
    config::{NetworkPolicy, PYTHON_BACKENDS, SolveConfig},
    runtime::process::capture,
    session::SessionPaths,
};
use anyhow::{Context, Result};
use rift_core::{ModelId, dependencies};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, Permissions},
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[cfg(target_os = "linux")]
pub(super) mod linux;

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

pub struct Environment {
    cwd: PathBuf,
    #[cfg(test)]
    pub report: PathBuf,
    pub tools_root: PathBuf,
    pub allowed_backends: Vec<AllowedBackend>,
    pub wheelhouse: Option<Wheelhouse>,
    shared_ortools: Vec<PathBuf>,
    #[cfg(target_os = "macos")]
    shared_extensions: Vec<(PathBuf, PathBuf)>,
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

pub struct Wheelhouse {
    path: PathBuf,
    pub hash: String,
    wheels: Vec<crate::package::Wheel>,
}

impl Environment {
    pub fn adaptive(
        paths: &SessionPaths,
        config: &SolveConfig,
        model: ModelId,
        socket: &Path,
        uv: &Path,
        cancel: &CancellationToken,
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
        let venv = root.join(".venv");
        let python = venv.join("bin/python");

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
        let (uv, base_python) = stage_python(&bin, uv, &mut access)?;
        let mut environment = BTreeMap::from([
            (
                "PATH".into(),
                format!("{}:{}/bin:/usr/bin:/bin", string(&bin)?, string(&venv)?),
            ),
            ("TMPDIR".into(), string(&scratch)?),
            // zsh uses TMPPREFIX for here-documents, defaulting to /tmp/zsh even with TMPDIR set.
            ("TMPPREFIX".into(), string(&scratch.join("zsh"))?),
            report_access,
            ("RIFT_MODEL_ID".into(), model.to_string()),
            ("RIFT_PYTHON".into(), string(&python)?),
            ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
            ("PYTHONNOUSERSITE".into(), "1".into()),
            ("VIRTUAL_ENV".into(), string(&venv)?),
            ("UV_CACHE_DIR".into(), string(&scratch.join("uv-cache"))?),
            ("UV_LINK_MODE".into(), "copy".into()),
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
            environment.insert(name.into(), config.budget.threads.to_string());
        }
        let mut allowed_backends =
            install_solver_tools(config, &bin, &mut access, &mut environment)?;
        let wheelhouse = install_wheelhouse(config, &root, cancel)?;
        extend_backend_interfaces(&mut allowed_backends, config, wheelhouse.as_ref());
        #[cfg(target_os = "linux")]
        {
            linux::set_solver_library_path(&access, &mut environment)?;
            linux::grant_runtime(&mut access, &bin, cancel)?;
            let readable = readable_paths(&access);
            access.retain(|path, mode| *mode != "deny" || is_visible(Path::new(path), &readable));
        }
        Ok(Self {
            cwd: paths.workspace.clone(),
            #[cfg(test)]
            report,
            tools_root: root,
            allowed_backends,
            wheelhouse,
            shared_ortools: Vec::new(),
            #[cfg(target_os = "macos")]
            shared_extensions: Vec::new(),
            uv,
            python,
            base_python,
            access,
            environment,
            online: config.settings.adaptive.network == NetworkPolicy::On,
            #[cfg(target_os = "macos")]
            socket: socket.to_owned(),
            #[cfg(target_os = "linux")]
            root: paths.root.clone(),
        })
    }

    pub fn proof_access(
        &mut self,
        paths: &SessionPaths,
        engine: &crate::verification::Engine,
    ) -> Result<()> {
        let bin = self.tools_root.join("bin");
        fs::rename(bin.join("rift"), bin.join("rift-proof"))?;
        crate::verification::copy_skill(&engine.home, &self.tools_root)?;
        let skill = self.tools_root.join("skills/verift");
        fs::write(
            skill.join("prepare.py"),
            include_bytes!("../../../../prompts/prepare.py"),
        )?;
        self.environment
            .insert("RIFT_SOURCE".into(), string(&paths.model())?);
        if engine.settings.reuse != "off" {
            // Avoid sending unrelated prepared examples to the host. This is
            // only a client filter. The host independently pins the original.
            use sha2::{Digest, Sha256};
            let mut sha = Sha256::new();
            std::io::copy(&mut fs::File::open(paths.model())?, &mut sha)?;
            self.environment.insert(
                "VERIFT_RIFT_WARM_SOURCE".into(),
                format!("{:x}", sha.finalize()),
            );
        }
        self.environment
            .insert("RIFT_VERIFT_SKILL".into(), string(&skill)?);
        let site = engine.home.join("site").canonicalize()?;
        // The VERIFT CLI and Python SDK both enter the same pinned executable.
        // The callback only exists in this sandbox. Host workers use env_clear.
        // Use the pinned worker directory directly. Only the authoring package
        // is visible to the sandbox, never the private verifier state.
        self.environment.insert(
            "PATH".into(),
            format!(
                "{}:{}",
                self.environment["PATH"],
                string(&site.join("verift/_bin"))?
            ),
        );
        self.environment.insert(
            "VERIFT_RIFT_CLIENT".into(),
            string(&bin.join("rift-proof"))?,
        );
        self.use_ortools(engine)?;
        let receipts = paths.draft_receipts();
        self.access.insert(string(&receipts)?, "read");
        self.environment
            .insert("RIFT_DRAFT_RECEIPTS".into(), string(&receipts)?);
        // Only the authoring package is readable, never the host state or private pins.
        for path in [
            &paths.workspace,
            &paths.artifacts,
            &paths.root.join("public"),
            &site.join("verift"),
        ] {
            self.access.insert(string(path)?, "read");
        }
        // A link in the session venv also works under python -I. Granting the
        // host site-packages directory would bypass the solver allowlist.
        let packages = self.tools_root.join("author");
        fs::create_dir(&packages)?;
        symlink(site.join("verift"), packages.join("verift"))?;
        self.environment
            .insert("PYTHONPATH".into(), string(&packages)?);
        let lean = engine.home.join("lean").canonicalize()?;
        self.access.insert(string(&lean)?, "read");
        self.environment
            .insert("VERIFT_LEAN_PREFIX".into(), string(&lean)?);
        self.environment.insert(
            "PATH".into(),
            format!(
                "{}:{}",
                self.environment["PATH"],
                string(&lean.join("bin"))?
            ),
        );
        // Standalone probes import the pinned libraries without access to host jobs.
        let mut libraries = Vec::new();
        for path in engine.author_libraries()? {
            let lib = string(&path)?;
            self.access.insert(lib.clone(), "read");
            libraries.push(lib);
        }
        self.environment
            .insert("LEAN_PATH".into(), libraries.join(":"));
        let setup = self.tools_root.join("scratch");
        engine.write_scratch_profiles(&setup)?;
        self.environment
            .insert("RIFT_LEAN_PROFILES".into(), string(&setup)?);
        let wrapper = bin.join("lean");
        fs::write(&wrapper, include_bytes!("lean.sh"))?;
        fs::set_permissions(&wrapper, Permissions::from_mode(0o500))?;
        let linker = bin.join("leanc");
        self.environment.insert(
            "RIFT_LEAN_NATIVE".into(),
            string(&engine.home.join("author-lean/libVeriftNative.a"))?,
        );
        fs::write(&linker, include_bytes!("leanc.sh"))?;
        fs::set_permissions(&linker, Permissions::from_mode(0o500))?;
        // Keep even the author's default local state outside the workspace
        // shared read-only with Observer. The managed cache is host-only.
        let state = paths.root.join("proof-agent/draft-state");
        fs::DirBuilder::new().mode(0o700).create(&state)?;
        self.access.insert(string(&state)?, "write");
        self.environment.insert(
            "RIFT_LEAN_PROFILE".into(),
            string(&state.join("scratch-profile"))?,
        );
        self.environment
            .insert("VERIFT_STATE_DIR".into(), string(&state)?);
        Ok(())
    }

    pub(crate) fn use_ortools(&mut self, engine: &crate::verification::Engine) -> Result<()> {
        if self
            .allowed_backends
            .iter()
            .any(|backend| backend.name == "cp-sat")
        {
            // The loader follows relative paths from cp_model_helper into .libs.
            // Preserve the wheel layout and expose no other host packages.
            for path in &engine.ortools {
                self.access.insert(string(path)?, "read");
            }
            self.shared_ortools.clone_from(&engine.ortools);
            #[cfg(target_os = "macos")]
            self.share_import_extensions(&engine.home.join("site").canonicalize()?)?;
            if !engine.settings.cp_sat {
                return Ok(());
            }
            let client = match self.environment.get("VERIFT_RIFT_CLIENT") {
                Some(proof) => proof.clone(),
                None => string(&self.tools_root.join("bin/rift"))?,
            };
            self.environment.insert("RIFT_CP_BROKER".into(), client);
        }
        Ok(())
    }

    // cp_model imports NumPy and pandas before the CP-SAT helper. On macOS
    // each newly unpacked .so would pay the code-signing cost again. Grant
    // only the individual extensions, never the host site-packages tree.
    #[cfg(target_os = "macos")]
    fn share_import_extensions(&mut self, site: &Path) -> Result<()> {
        let mut pending = vec![site.join("numpy"), site.join("pandas/_libs")];
        while let Some(dir) = pending.pop() {
            if !dir.symlink_metadata()?.is_dir() {
                continue;
            }
            for item in fs::read_dir(dir)? {
                let item = item?;
                let path = item.path();
                let kind = item.file_type()?;
                if kind.is_dir() {
                    pending.push(path);
                } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "so") {
                    let relative = path.strip_prefix(site)?.to_owned();
                    self.access.insert(string(&path)?, "read");
                    self.shared_extensions.push((path, relative));
                }
            }
        }
        Ok(())
    }

    fn site_packages(&self) -> Result<PathBuf> {
        let location = self.tools_root.join(".venv/lib");
        fs::read_dir(location)?
            .flatten()
            .map(|e| e.path().join("site-packages"))
            .find(|p| p.is_dir())
            .context("Python site-packages unavailable")
    }

    pub fn link_verift(&self) -> Result<()> {
        let site = self.site_packages()?;
        symlink(
            self.tools_root.join("author/verift").canonicalize()?,
            site.join("verift"),
        )?;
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
            .wheelhouse
            .iter()
            .flat_map(|catalog| &catalog.wheels)
            .map(|wheel| (wheel.name.as_str(), wheel.version()))
            .collect();
        json!({"python": path(&self.python), "uv": path(&self.uv), "packages": packages})
    }

    pub fn backend_policy_advisory(&self) -> bool {
        // Python wheels can expose bundled engines through importable native extensions.
        cfg!(target_os = "macos") || self.online || self.wheelhouse.is_some()
    }

    pub(crate) async fn prepare_python(&self) -> Result<()> {
        let Some(catalog) = &self.wheelhouse else {
            return Ok(());
        };
        self.run_uv(
            &[
                "venv",
                "--quiet",
                "--offline",
                "--python",
                &string(&self.base_python)?,
                self.environment["VIRTUAL_ENV"].as_str(),
            ],
            Duration::from_secs(30),
        )
        .await
        .context("create adaptive Python environment")?;

        let paths = catalog
            .wheels
            .iter()
            .filter(|wheel| wheel.name != "ortools" || self.shared_ortools.is_empty())
            .map(|wheel| string(&catalog.path.join(&wheel.file)))
            .collect::<Result<Vec<_>>>()?;
        // The lock already includes transitive dependencies. uv receives only verified wheels.
        let args: Vec<_> = [
            "pip",
            "install",
            "--quiet",
            "--no-cache",
            "--offline",
            "--no-index",
            "--no-deps",
            "--no-build",
        ]
        .into_iter()
        .chain(paths.iter().map(String::as_str))
        .collect();
        self.run_uv(&args, Duration::from_secs(120))
            .await
            .context("install locked Adaptive Python packages")?;
        let site = self.site_packages()?;
        for root in &self.shared_ortools {
            symlink(
                root,
                site.join(root.file_name().context("OR-Tools package name")?),
            )?;
        }
        #[cfg(target_os = "macos")]
        if !self.shared_extensions.is_empty() {
            let site = site.clone();
            let extensions = self.shared_extensions.clone();
            tokio::task::spawn_blocking(move || -> Result<()> {
                for (host, relative) in extensions {
                    let local = site.join(relative);
                    // uv installed these bytes from the locked session wheel.
                    // Keep scripts and metadata private, and never substitute
                    // a different build for the local extension.
                    if local.is_file() && fs::read(&local)? == fs::read(&host)? {
                        fs::remove_file(&local)?;
                        symlink(host, local)?;
                    }
                }
                Ok(())
            })
            .await??;
        }
        self.run_uv(
            &["pip", "check", "--quiet", "--offline"],
            Duration::from_secs(30),
        )
        .await
        .context("check locked Adaptive Python dependencies")?;

        // Only this run's private venv gets the adapter, never the wheel
        // cache, the host worker, or the user's Python installation.
        let broker = self.environment.contains_key("RIFT_CP_BROKER");
        if broker || self.environment.contains_key("VERIFT_RIFT_CLIENT") {
            fs::write(
                site.join("rift_broker.py"),
                include_bytes!("../broker/rift_broker.py"),
            )?;
            if broker {
                fs::write(
                    site.join("rift_broker.pth"),
                    "import rift_broker; rift_broker.install()\n",
                )?;
            }
        }
        Ok(())
    }

    async fn run_uv(&self, args: &[&str], timeout: Duration) -> Result<()> {
        let mut command = Command::new(&self.uv);
        command
            .args(args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(&self.environment);
        let (status, _, stderr) = capture(command, timeout).await?;
        anyhow::ensure!(status.success(), "uv exited with {status}: {stderr}");
        Ok(())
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
                    "env": self.environment, "timeoutMs": timeout_ms, "outputBytesCap": 8192,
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
                .unwrap_or_default()
                .chars()
                .filter(|ch| !ch.is_control() || *ch == '\n')
                .take(8192)
                .collect();
            anyhow::bail!(
                "adaptive sandbox failed {} {args:?} with exit {code} {stderr}",
                path.display()
            );
        }
        Ok(())
    }
}

fn stage_python(
    bin: &Path,
    executable: &Path,
    access: &mut BTreeMap<String, &'static str>,
) -> Result<(PathBuf, PathBuf)> {
    let python = if crate::bootstrap::using_fixtures() {
        PathBuf::from("/usr/bin/python3")
    } else {
        let prefix =
            dependencies::installed("python").context("Python is unavailable. Run rift setup")?;
        access.insert(string(&prefix.canonicalize()?)?, "read");
        prefix.join("bin/python3").canonicalize()?
    };
    let uv = bin.join("uv");
    symlink(executable, &uv)?;
    access.insert(string(executable)?, "read");
    Ok((uv, python))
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

fn extend_backend_interfaces(
    allowed: &mut Vec<AllowedBackend>,
    config: &SolveConfig,
    wheelhouse: Option<&Wheelhouse>,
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
    if let Some(catalog) = wheelhouse {
        for wheel in &catalog.wheels {
            if wheel.name == "highspy" {
                add_interface("highs", format!("python:highspy ({})", wheel.version()));
            }
            for (name, package, interface) in PYTHON_BACKENDS {
                if wheel.name == package
                    && config
                        .settings
                        .adaptive
                        .backends
                        .allows(name, config.settings.solver.backend)
                {
                    add_interface(
                        name,
                        format!("python:{interface} ({package} {})", wheel.version()),
                    );
                }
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

fn install_wheelhouse(
    config: &SolveConfig,
    tools: &Path,
    cancel: &CancellationToken,
) -> Result<Option<Wheelhouse>> {
    if crate::bootstrap::using_fixtures() {
        return Ok(None);
    }
    let candidate = dependencies::root()?.join("wheelhouse");
    let wheelhouse = tools.join("wheelhouse");
    let allow_highs = config
        .settings
        .adaptive
        .backends
        .allows("highs", config.settings.solver.backend);
    let (hash, wheels) = crate::package::freeze(
        &candidate,
        &wheelhouse,
        crate::package::locked_wheels(allow_highs)?,
        cancel,
    )?;
    Ok(Some(Wheelhouse {
        path: wheelhouse,
        hash,
        wheels,
    }))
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
