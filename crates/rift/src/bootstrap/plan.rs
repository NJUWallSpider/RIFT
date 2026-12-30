//! One inventory per launch. Only a change while waiting for consent can add a prompt. A preview never installs
//! anything and never asks Codex about the user's account.
use super::*;
use crate::{agent::LeanChecks, config::SolverSettings, package::Python};
use std::io::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Setup,
    Start,
    Solve,
}

pub(super) struct Inventory {
    pub solvers: [(Backend, SolverStatus); 4],
    pub uv: Result<(PathBuf, String)>,
    pub python: Result<Python>,
    pub lean: Option<LeanChecks>,
}

impl Inventory {
    pub async fn inspect(verify: bool) -> Result<Self> {
        let (solvers, uv) = tokio::join!(survey(), inspect_uv());
        let python = match &uv {
            Ok((path, _)) => Python::installed(path.clone()),
            Err(err) => Err(anyhow::anyhow!("{err:#}")),
        };
        let lean = if verify {
            Some(LeanChecks::inspect(
                &dependencies::data_dir()?.join("lean/4.36.0"),
            ))
        } else {
            None
        };
        Ok(Self {
            solvers,
            uv,
            python,
            lean,
        })
    }

    fn downloads(&self, mode: Mode) -> Result<Downloads> {
        let mut list = Downloads::default();
        if mode != Mode::Solve {
            let uv = match &self.uv {
                Ok((path, _)) => path.clone(),
                Err(err) => {
                    ensure!(dependencies::installed("uv").is_none(), "{err:#}");
                    list.add("uv");
                    dependencies::root()?.join("uv/uv")
                }
            };
            if mode == Mode::Setup || self.python.is_err() {
                list.setup_uv = Some(uv);
            }
            list.lean = self.lean.as_ref().is_some_and(|checks| !checks.ready());
            if list.lean && needs_elan()? {
                list.install_elan = true;
                list.add("elan");
            }
        }
        list.add("gmp");
        if list.setup_uv.is_some() {
            list.python()?;
        }
        list.codex();
        Ok(list)
    }

    fn for_solve(&self, config: &SolveConfig, quick: bool) -> Result<Downloads> {
        let mut list = self.downloads(if quick { Mode::Start } else { Mode::Solve })?;
        for (item, status) in &self.solvers {
            if worker_required(&config.settings.solver, *item) {
                status.provision(*item, &mut list)?;
            }
            if cli_required(config, *item) {
                provision_cli(*item, status, &mut list)?;
            }
        }
        Ok(list)
    }

    fn rows(&self, lang: Lang) -> Vec<SolverRow> {
        self.solvers
            .iter()
            .map(|(b, status)| status.row(*b, lang))
            .collect()
    }
}

pub(super) fn worker_required(solver: &SolverSettings, backend: Backend) -> bool {
    !solver.no_baseline && solver.backend == backend
}

pub(super) fn cli_required(config: &SolveConfig, backend: Backend) -> bool {
    let policy = &config.settings.adaptive.backends;
    policy.allows(backend.name(), config.settings.solver.backend)
        && (backend == Backend::Highs
            || matches!(
                policy,
                BackendPolicy::BaselineOnly | BackendPolicy::Allowlist(_)
            ))
}

pub(super) fn cli_archive(backend: Backend) -> &'static str {
    if backend == Backend::Highs {
        "highs-cli"
    } else {
        backend.name()
    }
}

pub(super) fn has_cli(backend: Backend, status: &SolverStatus) -> bool {
    matches!(status,SolverStatus::Local(s) if s.executable.is_some())
        || dependencies::executable(cli_archive(backend)).is_some()
}

fn provision_cli(backend: Backend, status: &SolverStatus, list: &mut Downloads) -> Result<()> {
    if !has_cli(backend, status) {
        if backend.requires_local_installation() {
            status.provision(backend, list)?;
            anyhow::bail!(
                "Install the {} CLI from the vendor or adjust adaptive.backends",
                backend.name()
            );
        }
        list.add(cli_archive(backend));
    }
    Ok(())
}

pub(crate) async fn setup(requested: Vec<Backend>, yes: bool, ui: Preferences) -> Result<()> {
    let inventory = Inventory::inspect(true).await?;
    let mut downloads = inventory.downloads(Mode::Setup)?;
    let mut choices = Vec::new();
    let mut optional = Vec::new();
    for (backend, status) in &inventory.solvers {
        if *backend == Backend::Highs {
            status.provision(*backend, &mut downloads)?;
            provision_cli(*backend, status, &mut downloads)?;
        } else if matches!(status, SolverStatus::Missing) && !backend.requires_local_installation()
        {
            choices.push(Choice {
                label: download_label(backend.name(), ui.lang),
                selected: requested.contains(backend),
            });
            optional.push(*backend);
        } else if requested.contains(backend) {
            status.provision(*backend, &mut downloads)?;
        }
    }
    let selected = approve(&downloads, inventory.rows(ui.lang), choices, yes, ui).await?;
    for (backend, install) in optional.into_iter().zip(selected) {
        if install {
            downloads.add(backend.name());
        }
    }
    provision(downloads, true, ui.lang).await?;
    let dir = dependencies::root()?;
    let dir = dir.display();
    let exe = crate::tui::command_name();
    match ui.lang {
        Lang::En => println!(
            "RIFT is ready in {dir}. Run {exe} start to sign in if needed and solve the example."
        ),
        Lang::Zh => println!("RIFT 已就绪，依赖目录为 {dir}。运行 {exe} start 登录并求解示例。"),
    }
    Ok(())
}

fn prerequisites(lang: Lang) -> Result<()> {
    for tool in ["git", "curl", "tar"] {
        ensure!(
            find_executable(tool, std::iter::empty()).is_some(),
            "{} {tool} · {}",
            lang.pick("Install", "请安装"),
            lang.pick("then rerun rift setup", "然后重新运行 rift setup")
        );
    }
    #[cfg(target_os = "linux")]
    ensure!(
        bubblewrap().is_absolute() && bubblewrap().is_file(),
        "{}",
        lang.pick(
            "Install bubblewrap with sudo apt install bubblewrap, then rerun rift setup",
            "请先运行 sudo apt install bubblewrap 安装 Bubblewrap，然后重新运行 rift setup"
        )
    );
    Ok(())
}

async fn provision(downloads: Downloads, setup: bool, lang: Lang) -> Result<()> {
    let lean = downloads.lean;
    if downloads.lean {
        prerequisites(lang)?;
    }
    install(downloads, lang).await?;
    if setup {
        eprintln!(
            "{}",
            lang.pick("Checking the Codex CLI", "正在检查 Codex CLI")
        );
        Installation::locate().await?;
    }
    if lean {
        eprintln!(
            "{}",
            lang.pick(
                "Preparing Lean and Mathlib. The first setup may take several minutes.",
                "正在准备 Lean 和 Mathlib，首次配置可能需要几分钟。"
            )
        );
        crate::agent::Environment::setup_lean()
            .await
            .context(lang.pick(
                "Rerun the same command to resume Lean setup with the cached dependencies",
                "重新运行原命令即可复用已缓存的依赖，继续准备 Lean",
            ))?;
    }
    Ok(())
}

pub(crate) async fn prepare_solve(
    config: &mut SolveConfig,
    yes: bool,
    ui: Preferences,
    quick: bool,
) -> Result<Python> {
    let help = ui.lang.pick(
        "Check Python and uv with rift setup",
        "请运行 rift setup 准备 Python 和 uv 环境",
    );
    if using_fixtures() {
        return Python::installed(local_uv().await.context(help)?).context(help);
    }
    let verify = !config.settings.solver.no_verify;
    let mut inventory = Inventory::inspect(verify).await?;
    if !quick {
        if let Err(err) = &inventory.python {
            anyhow::bail!("{help}: {err:#}");
        }
        if let Some(ref checks) = inventory.lean
            && !checks.ready()
        {
            crate::agent::Environment::check_lean().context(ui.lang.pick(
                "Run rift setup to prepare Lean",
                "请运行 rift setup 准备 Lean 环境",
            ))?;
        }
    }
    let mut downloads = inventory.for_solve(config, quick)?;
    let rows = if quick {
        inventory.rows(ui.lang)
    } else {
        Vec::new()
    };
    approve(&downloads, rows, Vec::new(), yes, ui).await?;
    // Revalidate after waiting for a person. A cache may have been replaced
    // in another terminal. Nothing outside the approved set can be fetched.
    if !yes && !downloads.labels(ui.lang).is_empty() {
        let mut accepted = downloads;
        loop {
            inventory = Inventory::inspect(verify).await?;
            downloads = inventory.for_solve(config, quick)?;
            let extra = downloads.additional_to(&accepted);
            if extra.labels(ui.lang).is_empty() {
                break;
            }
            eprintln!(
                "{}",
                ui.lang.pick(
                    "Local dependencies changed while waiting",
                    "等待期间本地依赖已变化"
                )
            );
            approve(&extra, Vec::new(), Vec::new(), false, ui).await?;
            accepted = downloads;
        }
    }
    let changed = downloads.setup_uv.is_some();
    provision(downloads, false, ui.lang).await?;
    config.local_solvers = inventory
        .solvers
        .into_iter()
        .filter_map(|(backend, status)| match status {
            SolverStatus::Local(local) => Some((backend.name(), local)),
            _ => None,
        })
        .collect();
    if changed {
        Python::installed(local_uv().await.context(help)?).context(help)
    } else {
        inventory.python.context(help)
    }
}

pub(crate) fn device_login(requested: bool) -> bool {
    requested
        || [
            "SSH_CONNECTION",
            "SSH_TTY",
            "WSL_DISTRO_NAME",
            "WSL_INTEROP",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
}

pub(crate) fn describe(config: &SolveConfig, lang: Lang, out: &mut dyn Write) -> Result<()> {
    let settings = &config.settings;
    let s = &settings.solver;
    writeln!(
        out,
        "{} · {}   {} s   {} {}",
        lang.pick("Model", "模型"),
        config.mps.display(),
        s.time_limit,
        lang.pick("target gap", "目标间隙"),
        crate::tui::percent(s.relative_gap)
    )?;
    let name = if s.no_baseline {
        "--no-baseline".to_string()
    } else {
        archive_label(s.backend.name())
    };
    writeln!(
        out,
        "{} · {}   Adaptive {}   {} · MIPLIB + {}",
        lang.pick("Baseline threads", "基线线程"),
        config.budget.baseline_threads,
        config.budget.adaptive_threads,
        name,
        if s.no_verify {
            "--no-verify"
        } else {
            "Lean 4.36.0 / Mathlib"
        }
    )?;
    writeln!(
        out,
        "Adaptive · {} ({})   Observer · {}   {} · {}",
        settings.adaptive.model,
        settings.adaptive.effort,
        if settings.observer.enabled {
            &settings.observer.model
        } else {
            lang.pick("off", "关闭")
        },
        lang.pick("allowed tools", "可用工具"),
        settings.adaptive.backends
    )?;
    if let Some(mib) = config.budget.memory_limit_mib {
        writeln!(out, "{} · {mib} MiB", lang.pick("Memory limit", "内存上限"))?;
    }
    writeln!(out,"{}",lang.pick("Codex remote inference may use account quota. Model data and tool output may enter the agent context.","Codex 远端推理可能消耗账户额度。模型数据和工具输出可能进入远端上下文。"))?;
    writeln!(out,"{} · {}   {}",lang.pick("Agent tool network","工具联网"),settings.adaptive.network.name(),
        lang.pick("Applies only to tools. Setup is outside the time limit. Freezing and reading the model count.","仅限制 Agent 工具。准备时间不计入预算，冻结与读取模型计入。"))?;
    if s.no_verify {
        writeln!(out,"{}",lang.pick("Comparison mode accepts unproved agent bounds. Candidate solutions still require MIPLIB verification.", "对照模式允许未证明的 Agent 界参与终止。候选解仍需通过 MIPLIB 核验。"))?;
    }
    Ok(())
}

pub(crate) async fn preview(config: &SolveConfig, bundled: bool, device_auth: bool) -> Result<()> {
    let lang = Preferences::from_ui(&config.settings.ui).lang;
    let inventory = Inventory::inspect(!config.settings.solver.no_verify).await?;
    let downloads = inventory.for_solve(config, true)?;
    crate::tui::write_report(|out| {
        write_preview(
            out,
            config,
            lang,
            bundled,
            device_auth,
            &inventory,
            &downloads,
        )
    })
}

fn write_preview(
    out: &mut dyn Write,
    config: &SolveConfig,
    lang: Lang,
    bundled: bool,
    device_auth: bool,
    inventory: &Inventory,
    downloads: &Downloads,
) -> Result<()> {
    if bundled {
        writeln!(
            out,
            "{}",
            lang.pick(
                "Bundled example · expected objective 4",
                "内置示例 · 预期目标值为 4"
            )
        )?;
    }
    describe(config, lang, out)?;
    let checker = rift_core::miplib::version().unwrap_or_else(|err| format!("{err}"));
    writeln!(
        out,
        "{} · {checker}",
        lang.pick("Solution checker", "解检查器")
    )?;
    writeln!(
        out,
        "{} · {}",
        lang.pick("Config", "配置"),
        crate::config::config_path()?.display()
    )?;
    writeln!(
        out,
        "{} · {}",
        lang.pick("Results", "结果目录"),
        dependencies::data_dir()?.join("runs").display()
    )?;
    let mut reuse = Vec::new();
    if let Ok((_, version)) = &inventory.uv {
        reuse.push(format!("uv {version}"));
    }
    if inventory.python.is_ok() {
        reuse.push(archive_label("python"));
    }
    if dependencies::installed("gmp").is_some() {
        reuse.push(archive_label("gmp"));
    }
    if std::env::var_os("RIFT_CODEX_PATH").is_some() {
        reuse.push(
            lang.pick("RIFT_CODEX_PATH (unchecked)", "RIFT_CODEX_PATH（未核实）")
                .into(),
        );
    } else if dependencies::installed("codex").is_some() {
        reuse.push(archive_label("codex"));
    }
    if let Some(checks) = &inventory.lean {
        for (name, ready) in [
            ("Lean 4.36.0", checks.toolchain.is_ok()),
            ("RIFT Lean", checks.library.is_ok()),
            ("rift-export", checks.exporter.is_ok()),
            ("Mathlib", checks.mathlib.is_ok()),
        ] {
            if ready {
                reuse.push(name.into());
            }
        }
    }
    for (backend, status) in &inventory.solvers {
        if worker_required(&config.settings.solver, *backend) {
            match crate::backend::worker_path(*backend) {
                Ok(path) => reuse.push(format!(
                    "rift-worker-{} ({})",
                    backend.name(),
                    path.display()
                )),
                Err(err) => writeln!(
                    out,
                    "{} · {err:#}",
                    lang.pick("Reinstall RIFT", "请重新安装 RIFT")
                )?,
            }
            if matches!(status, SolverStatus::Local(_) | SolverStatus::Cached) {
                reuse.push(status.row(*backend, lang).summary(lang == Lang::Zh));
            }
        }
        if cli_required(config, *backend) && has_cli(*backend, status) {
            reuse.push(format!("{} CLI", backend.name()));
        }
    }
    for (key, required, item) in crate::runtime::resources::diagnose(config.budget, lang) {
        if required || item.is_ok() {
            writeln!(out, "{key} · {}", item.unwrap_or_else(|e| format!("{e:#}")))?;
        }
    }
    let list = |items: Vec<String>| {
        if items.is_empty() {
            lang.pick("none", "无").into()
        } else {
            items.join(", ")
        }
    };
    writeln!(out, "{} · {}", lang.pick("Reuse", "将复用"), list(reuse))?;
    writeln!(
        out,
        "{} · {}",
        lang.pick("Downloads", "将下载"),
        list(downloads.labels(lang))
    )?;
    if downloads.lean {
        writeln!(out, "{}",lang.pick("First install on disk · Lean project ~2–2.3 GB + toolchain ~3.3 GB, plus Python, solver and temporary files. Cached components are reused.", "首次安装占用 · Lean 项目约 2–2.3 GB，工具链约 3.3 GB，另需 Python、求解器和临时空间。已有缓存可复用。"))?;
        if let Err(e) = prerequisites(lang) {
            writeln!(out, "{e:#}")?;
        }
    }
    writeln!(out, "{} · rift login{}",lang.pick("Sign-in and remote availability unknown. Remove --plan to review downloads, check sign-in and solve","登录与远端可用性未知。去掉 --plan 即可确认下载、检查登录并启动求解"),if device_login(device_auth){" --device-auth"}else{""})?;
    Ok(())
}
