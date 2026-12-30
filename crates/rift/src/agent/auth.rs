use crate::{
    config::data_dir,
    runtime::process::{ManagedProcess, capture},
    tui::Lang,
};
use anyhow::{Context, Result, bail, ensure};
use rift_core::dependencies;
use std::{
    env,
    fs::DirBuilder,
    io::{self, IsTerminal},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::PathBuf,
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command};

#[derive(Clone)]
pub struct Installation {
    executable: PathBuf,
    pub home: PathBuf,
    pub version: String,
}

impl Installation {
    pub async fn locate() -> Result<Self> {
        Self::locate_in(data_dir()?.join("codex")).await
    }

    pub async fn locate_in(home: PathBuf) -> Result<Self> {
        Self::probe(home, true).await
    }

    /// Check the local CLI and profile without creating an empty account directory.
    pub async fn inspect() -> Result<Self> {
        Self::probe(data_dir()?.join("codex"), false).await
    }

    async fn probe(home: PathBuf, create: bool) -> Result<Self> {
        let executable = match env::var_os("RIFT_CODEX_PATH") {
            Some(path) => {
                let path = PathBuf::from(path);
                ensure!(
                    path.is_absolute(),
                    "RIFT_CODEX_PATH must be an absolute executable path"
                );
                let path = path
                    .canonicalize()
                    .context("find configured Codex executable")?;
                let metadata = path.metadata()?;
                ensure!(
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
                    "configured Codex path is not executable"
                );
                path
            }
            None => dependencies::executable("codex")
                .context("Codex CLI is unavailable. Run rift setup")?,
        };
        #[cfg(target_os = "linux")]
        let executable = native_linux_executable(executable)?;
        let mut command = Command::new(&executable);
        command.arg("--version");
        // macOS may take several seconds to check a newly installed executable.
        let (status, reported, _) = capture(command, Duration::from_secs(45))
            .await
            .with_context(|| {
                format!(
                    "check Codex CLI at {}. Run rift setup to resume",
                    executable.display()
                )
            })?;
        ensure!(status.success(), "could not read Codex CLI version");
        let version = reported
            .trim()
            .strip_prefix("codex-cli ")
            .context("unrecognized Codex CLI version")?;
        let expected = dependencies::version("codex");
        ensure!(
            version == expected,
            "RIFT requires Codex CLI {expected}; installed version is {version}"
        );
        if create {
            DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(&home)?;
        }
        let home = if create || home.try_exists()? {
            let home = home.canonicalize()?;
            let metadata = home.metadata()?;
            ensure!(
                metadata.is_dir() && metadata.permissions().mode() & 0o077 == 0,
                "RIFT Codex home must be private"
            );
            home
        } else {
            home
        };
        Ok(Self {
            executable,
            home,
            version: version.into(),
        })
    }

    #[cfg(target_os = "linux")]
    pub fn executable(&self) -> &std::path::Path {
        &self.executable
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command.env_clear().env("CODEX_HOME", &self.home);
        // Codex owns authentication and API transport. Tool environments are
        // constructed by the sandbox from an empty set of inherited variables.
        for name in [
            "HOME",
            "PATH",
            "TERM",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "TMPDIR",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
        ] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        #[cfg(feature = "test-fixtures")]
        for name in ["RIFT_TEST_CODEX_SCENARIO", "RIFT_TEST_CODEX_TRACE"] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        command.arg("-c").arg("cli_auth_credentials_store=\"file\"");
        command
    }

    pub async fn authenticated(&self) -> Result<bool> {
        let mut command = self.command();
        command.args(["login", "status"]);
        let (status, _, _) = capture(command, Duration::from_secs(8)).await?;
        Ok(status.success())
    }

    pub async fn require_login(&self, interactive: bool, lang: Lang) -> Result<()> {
        if self.authenticated().await? {
            return Ok(());
        }
        if !interactive || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
            bail!(
                "AUTH_REQUIRED: {}",
                lang.pick(
                    "run rift login before starting a non-interactive solve",
                    "请先运行 rift login 登录，再启动非交互求解"
                )
            );
        }
        eprintln!("{}", lang.pick(
            "RIFT requires Codex authentication.\n\n[1] Sign in with ChatGPT\n[2] Use OPENAI_API_KEY\n[3] Exit",
            "RIFT 需要登录 Codex。\n\n[1] 使用 ChatGPT 登录\n[2] 使用 OPENAI_API_KEY\n[3] 退出"
        ));
        let mut choice = String::new();
        io::stdin().read_line(&mut choice)?;
        match choice.trim() {
            "1" => {
                self.sign_in(false, std::env::var_os("SSH_CONNECTION").is_some(), lang)
                    .await?
            }
            "2" => self.sign_in(true, false, lang).await?,
            _ => bail!(
                "AUTH_REQUIRED: {}",
                lang.pick("no Codex login selected", "未选择 Codex 登录方式")
            ),
        }
        ensure!(
            self.authenticated().await?,
            "AUTH_REQUIRED: {}",
            lang.pick("Codex authentication is incomplete", "Codex 尚未完成登录")
        );
        Ok(())
    }

    pub async fn login(&self, api_key: bool, device: bool, lang: Lang) -> Result<()> {
        if self.authenticated().await? {
            println!(
                "{}",
                lang.pick("Already logged in to Codex.", "已登录 Codex。")
            );
            return Ok(());
        }
        self.sign_in(api_key, device, lang).await
    }

    async fn sign_in(&self, api_key: bool, device: bool, lang: Lang) -> Result<()> {
        let mut command = self.command();
        command
            .arg("login")
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        if device {
            command.arg("--device-auth");
        }
        let credential = if api_key {
            let key = env::var("OPENAI_API_KEY").context(lang.pick(
                "set OPENAI_API_KEY for this login",
                "请先设置 OPENAI_API_KEY",
            ))?;
            ensure!(
                !key.trim().is_empty(),
                "{}",
                lang.pick("OPENAI_API_KEY is empty", "OPENAI_API_KEY 为空")
            );
            command.arg("--with-api-key").stdin(Stdio::piped());
            Some(key)
        } else {
            command.stdin(Stdio::inherit());
            None
        };
        let mut process = ManagedProcess::spawn(command)?;
        if let Some(key) = credential {
            let mut input = process.child.stdin.take().context("Codex login stdin")?;
            input.write_all(key.as_bytes()).await?;
            input.write_all(b"\n").await?;
            input.shutdown().await?;
        }
        ensure!(
            process.wait().await?.success(),
            "{}",
            lang.pick("Codex login failed", "Codex 登录失败")
        );
        Ok(())
    }

    pub async fn logout(&self) -> Result<()> {
        let mut command = self.command();
        command.arg("logout");
        let mut process = ManagedProcess::spawn(command)?;
        ensure!(process.wait().await?.success(), "Codex logout failed");
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn native_linux_executable(executable: PathBuf) -> Result<PathBuf> {
    // Bubblewrap re-enters Codex by its real path. Managed installations can
    // be shared through a symlink, including a symlink to the npm launcher.
    let executable = executable
        .canonicalize()
        .context("resolve the Codex sandbox executable")?;
    if executable.file_name().is_none_or(|name| name != "codex.js") {
        return Ok(executable);
    }
    let package = executable
        .parent()
        .and_then(std::path::Path::parent)
        .context("invalid npm Codex installation path")?;
    let (platform, target) = match std::env::consts::ARCH {
        "x86_64" => ("codex-linux-x64", "x86_64-unknown-linux-musl"),
        "aarch64" => ("codex-linux-arm64", "aarch64-unknown-linux-musl"),
        _ => bail!("set RIFT_CODEX_PATH to the native Codex executable on this platform"),
    };
    let scope = package.parent().context("invalid npm Codex package root")?;
    for root in [
        scope.join(platform),
        package.join("node_modules").join("@openai").join(platform),
        package.to_owned(),
    ] {
        let native = root.join("vendor").join(target).join("bin/codex");
        if native.is_file() {
            return native
                .canonicalize()
                .context("resolve native Codex executable");
        }
    }
    bail!("native Codex binary is missing; set RIFT_CODEX_PATH to an installed Codex executable")
}

#[cfg(target_os = "linux")]
#[test]
fn linux_shared_codex_installation_uses_the_real_executable() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let shared = temp.path().join("shared");
    std::fs::create_dir(&shared)?;
    std::fs::write(shared.join("codex"), b"")?;
    let link = temp.path().join("dependencies");
    std::os::unix::fs::symlink(&shared, &link)?;
    assert_eq!(
        native_linux_executable(link.join("codex"))?,
        shared.canonicalize()?.join("codex")
    );
    Ok(())
}
