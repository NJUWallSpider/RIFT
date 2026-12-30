//! Local readiness report. Optional failures are visible but do not fail CI.
use super::{
    plan::{self, Inventory},
    *,
};
use crate::{
    backend::Worker,
    cli::{ReadFormat, SolveArgs},
    config::{Settings, config_path},
    runtime::resources,
};
use serde::Serialize;

#[derive(Serialize)]
struct Check {
    id: String,
    required: bool,
    status: &'static str,
    detail: String,
    remedy: Option<String>,
}

impl Check {
    fn description_zh(&self) -> Option<&'static str> {
        if self.status == "ready" {
            return None;
        }
        Some(match self.id.as_str() {
            "uv" => "缺少可用的 uv",
            "codex" => "无法使用 Codex CLI",
            "config" => "配置无效",
            "python" => "共享 Python 环境不可用",
            "gmp" => "需要安装 GMP",
            "checker" => "解检查器不可用",
            "lean" => "Lean 工具链不可用",
            "exporter" => "缺少可用的模型导出器",
            "mathlib" => "Mathlib 缓存未就绪",
            "lean.library" => "RIFT 证明库未就绪",
            "bubblewrap" => "无法启动隔离环境",
            "resources.affinity" => "无法分配处理器核心",
            "resources.cgroup" => "无法确认资源控制权限",
            _ => return None,
        })
    }
}

#[derive(Default)]
struct Report(Vec<Check>);

impl Report {
    fn push(&mut self, id: &str, required: bool, result: Result<String>, remedy: &str) {
        let (status, detail, remedy) = match result {
            Ok(detail) => ("ready", detail, None),
            Err(error) => (
                if id == "config" {
                    "invalid"
                } else {
                    "unavailable"
                },
                format!("{error:#}"),
                Some(remedy.into()),
            ),
        };
        self.0.push(Check {
            id: id.into(),
            required,
            status,
            detail,
            remedy,
        });
    }

    async fn account(&mut self, lang: Lang) {
        let cli = Installation::inspect().await;
        let auth = match &cli {
            Ok(cli) if cli.home.is_dir() => cli.authenticated().await,
            _ => Ok(false),
        }
        .and_then(|ok| {
            ensure!(
                ok,
                "AUTH_REQUIRED · {}",
                lang.pick("sign-in unconfirmed", "尚未确认登录")
            );
            Ok(lang
                .pick("signed in locally, quota unknown", "已在本机登录，额度未知")
                .into())
        });
        self.push("codex", true, cli.map(|cli| cli.version), "rift setup");
        self.push(
            "authentication",
            true,
            auth,
            if plan::device_login(false) {
                "rift login --device-auth"
            } else {
                "rift login"
            },
        );
    }

    async fn solver(
        &mut self,
        config: &SolveConfig,
        backend: Backend,
        status: &SolverStatus,
        lang: Lang,
    ) {
        let id = backend.name();
        let repair = match backend {
            Backend::Highs => "rift setup",
            Backend::Scip => "rift setup --with scip",
            Backend::Gurobi | Backend::Copt => lang.pick(
                "Install the vendor SDK and license, then run rift backends",
                "安装厂商 SDK 和许可证，再运行 rift backends",
            ),
        };
        let worker = match status {
            SolverStatus::Local(local) => Worker::probe_selected(backend, Some(local)).await,
            SolverStatus::Cached => Worker::probe_selected(backend, None).await,
            SolverStatus::Invalid(reason) => Err(anyhow::anyhow!("{reason}")),
            SolverStatus::Missing => Err(anyhow::anyhow!(
                "{}",
                status.row(backend, lang).summary(lang == Lang::Zh)
            )),
        };
        let shipped = crate::backend::worker_path(backend);
        let remedy = if shipped.is_err() {
            lang.pick(
                "Reinstall RIFT with its workers",
                "请重新安装包含 Worker 的 RIFT",
            )
        } else {
            repair
        };
        self.push(
            &format!("worker.{id}"),
            plan::worker_required(&config.settings.solver, backend),
            shipped
                .and_then(|path| Ok(format!("{} · {}", worker?.manifest.version, path.display()))),
            remedy,
        );
        let cli = if plan::has_cli(backend, status) {
            Ok(archive_label(id))
        } else {
            Err(anyhow::anyhow!("{} CLI", lang.pick("Missing", "缺少")))
        };
        self.push(
            &format!("cli.{id}"),
            plan::cli_required(config, backend),
            cli,
            repair,
        );
    }

    async fn inspect(&mut self, config: &SolveConfig, lang: Lang) -> Result<()> {
        let inventory = Inventory::inspect(true).await?;
        self.account(lang).await;
        let setup = "rift setup";
        self.push(
            "uv",
            true,
            inventory.uv.map(|(p, v)| format!("{v} · {}", p.display())),
            setup,
        );
        self.push(
            "python",
            true,
            inventory.python.map(|p| p.executable.display().to_string()),
            setup,
        );
        self.push(
            "gmp",
            true,
            dependencies::installed("gmp")
                .map(|p| p.display().to_string())
                .context("GMP"),
            setup,
        );
        self.push(
            "checker",
            true,
            rift_core::miplib::version().map_err(Into::into),
            lang.pick(
                "Check GMP and reinstall RIFT with rift-solchecker",
                "检查 GMP 并重新安装包含 rift-solchecker 的 RIFT",
            ),
        );
        for (backend, status) in inventory.solvers {
            self.solver(config, backend, &status, lang).await;
        }
        let required = !config.settings.solver.no_verify;
        if let Some(lean) = inventory.lean {
            for (id, path) in [
                ("lean", lean.toolchain),
                ("exporter", lean.exporter),
                ("mathlib", lean.mathlib),
            ] {
                self.push(id, required, path.map(|p| p.display().to_string()), setup);
            }
            self.push(
                "lean.library",
                required,
                lean.library.map(|()| "RIFT.olean".into()),
                setup,
            );
        }
        #[cfg(target_os = "linux")]
        self.push(
            "bubblewrap",
            required,
            check_bubblewrap().await,
            "sudo apt install bubblewrap",
        );
        for (key, required, result) in resources::diagnose(config.budget, lang) {
            self.push(key,required,result,lang.pick("Use equal thread counts with no memory cap, or delegate Linux cgroup v2 controllers","使用相同线程数并移除内存上限，或在 Linux 上委派 cgroup v2 控制器"));
        }
        let compiler = ["c++", "clang++", "g++"]
            .into_iter()
            .find_map(|name| find_executable(name, std::iter::empty()));
        self.push(
            "cpp",
            false,
            compiler.map(|p| p.display().to_string()).context("C++"),
            lang.pick(
                "Install a C++ compiler for development",
                "开发时请安装 C++ 编译器",
            ),
        );
        Ok(())
    }

    fn print(&self, format: ReadFormat, lang: Lang) -> Result<bool> {
        let ready = self
            .0
            .iter()
            .all(|check| !check.required || check.status == "ready");
        crate::tui::write_report(|out| {
            if format == ReadFormat::Json {
                let json = serde_json::json!({"schema_version":1,"platform":crate::session::target(),"ready":ready,"checks":self.0});
                writeln!(out, "{json}")?;
                return Ok(());
            }
            let title = if ready {
                lang.pick("Local requirements met", "本地准备就绪")
            } else {
                lang.pick("Not ready", "尚未就绪")
            };
            writeln!(
                out,
                "{title} · {} · {}",
                crate::session::target(),
                lang.pick("Remote service and quota unchecked", "未检查远端服务和额度")
            )?;
            for (index, title) in [
                lang.pick("Must fix", "必须修复"),
                lang.pick("Optional", "按需安装"),
                lang.pick("Ready", "已就绪"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut heading = false;
                for check in &self.0 {
                    let group = if check.status == "ready" {
                        2
                    } else if check.required {
                        0
                    } else {
                        1
                    };
                    if group != index {
                        continue;
                    }
                    if !heading {
                        writeln!(out, "\n{title}")?;
                        heading = true;
                    }
                    write!(out, "  {:<20} ", check.id)?;
                    if lang == Lang::Zh
                        && let Some(label) = check.description_zh()
                    {
                        write!(out, "{label} · ")?;
                    }
                    write!(out, "{}", check.detail)?;
                    if let Some(repair) = &check.remedy {
                        write!(out, " → {repair}")?;
                    }
                    writeln!(out)?;
                }
            }
            Ok(())
        })?;
        Ok(ready)
    }
}

#[cfg(target_os = "linux")]
async fn check_bubblewrap() -> Result<String> {
    let path = bubblewrap();
    ensure!(
        path.is_absolute() && path.is_file(),
        "missing {}",
        path.display()
    );
    let mut command = tokio::process::Command::new(&path);
    command.args([
        "--unshare-all",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "/bin/true",
    ]);
    let (status, _, err) = capture(command, Duration::from_secs(5)).await?;
    ensure!(status.success(), "bubblewrap: {}", err.trim());
    Ok(path.display().to_string())
}

pub(crate) async fn doctor(
    strict: bool,
    format: ReadFormat,
    language: Option<String>,
) -> Result<u8> {
    let loaded = Settings::load();
    let lang = Lang::from_setting(
        language
            .as_deref()
            .or_else(|| loaded.as_ref().ok().map(|s| s.ui.language.as_str()))
            .unwrap_or("auto"),
    );
    let resolve = |settings: Settings| {
        settings.resolve(SolveArgs {
            mps: Some("first.mps".into()),
            ..Default::default()
        })
    };
    let mut report = Report::default();
    let config = match loaded.and_then(resolve) {
        Ok(config) => {
            report.push(
                "config",
                true,
                config_path().map(|p| p.display().to_string()),
                "rift config show",
            );
            config
        }
        Err(err) => {
            report.push(
                "config",
                true,
                Err(err),
                lang.pick(
                    "Fix config.toml and run rift config show",
                    "修正 config.toml 后运行 rift config show",
                ),
            );
            resolve(Settings::default())?
        }
    };
    if let Err(err) = report.inspect(&config, lang).await {
        report.push("environment", true, Err(err), "rift setup");
    }
    let ready = report.print(format, lang)?;
    Ok(u8::from(strict && !ready))
}
