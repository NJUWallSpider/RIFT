use super::{auth::Installation, codex::Client};
use crate::{
    config::{NetworkPolicy, SolveConfig},
    session::SessionPaths,
};
use anyhow::{Context, Result, ensure};
use rift_core::ModelId;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub const PROFILE: &str = "rift-session";

pub struct Environment {
    cwd: PathBuf,
    pub report: PathBuf,
    pub input: PathBuf,
    access: BTreeMap<String, &'static str>,
    environment: BTreeMap<String, String>,
    online: bool,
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
        fs::copy(std::env::current_exe()?, &report)?;
        fs::set_permissions(&report, Permissions::from_mode(0o500))?;
        let scratch = paths.workspace.join("tmp");
        fs::create_dir_all(&scratch)?;
        let mut access = BTreeMap::from([(":minimal".into(), "read")]);
        for (path, mode) in [
            (paths.workspace.as_path(), "write"),
            (paths.input.as_path(), "read"),
            (root.as_path(), "read"),
            (socket.parent().context("report socket directory")?, "read"),
        ] {
            access.insert(string(path)?, mode);
        }
        let mut environment = BTreeMap::from([
            ("PATH".into(), format!("{}:/usr/bin:/bin", string(&bin)?)),
            ("TMPDIR".into(), string(&scratch)?),
            ("RIFT_REPORT_SOCKET".into(), string(socket)?),
            ("RIFT_MODEL_ID".into(), model.to_string()),
        ]);
        for name in [
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
            "MKL_NUM_THREADS",
            "NUMEXPR_NUM_THREADS",
        ] {
            environment.insert(name.into(), config.budget.adaptive_threads().to_string());
        }
        Ok(Self {
            cwd: paths.workspace.clone(),
            report,
            input: paths.input.clone(),
            access,
            environment,
            online: config.settings.adaptive.network == NetworkPolicy::On,
        })
    }

    pub fn command(&self, install: &Installation) -> Result<Command> {
        let mut command = install.command();
        let filesystem = inline(&self.access)?;
        let env = inline(&self.environment)?;
        for override_ in [
            format!("default_permissions={PROFILE:?}"),
            format!(
                "permissions.{PROFILE}={{filesystem={filesystem},network={{enabled={}}}}}",
                self.online
            ),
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
        ] {
            command.arg("-c").arg(override_);
        }
        command.arg("app-server").current_dir(&self.cwd);
        Ok(command)
    }

    /// Probe the kernel-enforced permissions before sending the model to Codex.
    pub async fn check(&self, client: &Client, paths: &SessionPaths) -> Result<()> {
        let permitted = self.cwd.join(".rift-probe-write");
        let denied = paths.root.join(".rift-probe-private");
        fs::write(&denied, "RIFT policy fixture")?;
        let check = async {
            for (name, args, success) in [
                (
                    "read original model",
                    vec![
                        "/usr/bin/head".into(),
                        "-c".into(),
                        "1".into(),
                        string(&paths.model())?,
                    ],
                    true,
                ),
                (
                    "write workspace",
                    vec!["/usr/bin/touch".into(), string(&permitted)?],
                    true,
                ),
                (
                    "read private session file",
                    vec!["/bin/cat".into(), string(&denied)?],
                    false,
                ),
                (
                    "write private session file",
                    vec!["/usr/bin/touch".into(), string(&denied)?],
                    false,
                ),
            ] {
                let result = client
                    .request(
                        "command/exec",
                        json!({
                            "command": args, "cwd": self.cwd, "permissionProfile": PROFILE,
                            "timeoutMs": 2500, "outputBytesCap": 1024,
                        }),
                    )
                    .await
                    .with_context(|| format!("verify permission to {name}"))?;
                let code = result
                    .get("exitCode")
                    .and_then(|code| code.as_i64())
                    .context("permission probe returned no exit status")?;
                ensure!(
                    (code == 0) == success,
                    "adaptive sandbox failed the {name:?} probe"
                );
            }
            Ok(())
        }
        .await;
        let _ = fs::remove_file(permitted);
        let _ = fs::remove_file(denied);
        check
    }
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
