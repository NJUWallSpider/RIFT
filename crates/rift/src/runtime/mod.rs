mod driver;
#[cfg(target_os = "linux")]
mod linux;
pub mod process;
pub mod resources;
#[cfg(test)]
mod sandbox_tests;
mod verification;

use self::{driver::Running, verification::SolutionChecks};
use crate::{
    agent::{
        Startup,
        adaptive::{self, Adaptive},
        auth::Installation,
        observer::{self, Observer},
    },
    artifact::ArtifactStore,
    backend::{self, Worker},
    config::{Backend, SolveConfig, data_dir},
    ipc::ReportSocket,
    journal::Journal,
    session::{self, Manifest, SessionPaths},
};
use anyhow::{Context, Result};
use resources::Resources;
use rift_core::{
    SessionId,
    bounds::{Finite, ObjectiveSense},
    claim::TrustLevel,
    controller::Controller,
    event::{Event, Lane, LaneExit, LaneExitKind},
    result::SolveResult,
    state::{AdaptiveStatus, LaneState, LaneStatus, SolveSnapshot},
};
use serde::Serialize;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinSet};
use tokio_util::sync::CancellationToken;

pub use driver::{ClaimReceipt, Clock, EventSink, ObserverSink};

#[derive(Debug, thiserror::Error)]
#[error("session is finalizing")]
pub(crate) struct SessionFinalizing;

pub struct RunOutcome {
    pub root: PathBuf,
    pub result: SolveResult,
    pub export_error: Option<anyhow::Error>,
}

pub async fn solve(
    config: SolveConfig,
    worker: Option<Worker>,
    codex: Installation,
    python: crate::package::Python,
    requested_cancel: CancellationToken,
) -> Result<RunOutcome> {
    let config = Arc::new(config);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as u64;
    let clock = Clock::start(config.budget.time_limit);
    let id = SessionId(uuid::Uuid::new_v4());
    let cancel = CancellationToken::new();
    let _cleanup = cancel.clone().drop_guard();
    let resources = Resources::prepare(id, config.budget)?;
    let paths = SessionPaths::create(
        &data_dir()?,
        id,
        config
            .mps
            .extension()
            .is_some_and(|extension| extension == "gz"),
    )?;
    // A reader can distinguish a live solve from an interrupted directory.
    // Kernel locks are released even on SIGKILL. A committed result wins.
    let active = std::fs::File::create_new(paths.root.join("run.lock"))?;
    active.lock()?;
    let staged = crate::runs::Staged::new(&paths, config.settings.solver.keep_input);
    let (mut socket, bindings) = ReportSocket::bind()?;
    let solves = socket.enable_solves();
    let socket_path = socket.path().to_owned();
    #[cfg(target_os = "linux")]
    let relay = crate::ipc_relay::Relay::create(paths.report_mailbox(), socket_path.clone())?;
    let mut tasks = JoinSet::new();
    let host_python = python.base.clone();
    let startup = Startup::start(
        &mut tasks,
        paths.clone(),
        Arc::clone(&config),
        socket_path,
        python,
        cancel.clone(),
    );
    let history = crate::tui::enabled(&config).then(|| Arc::new(crate::tui::History::default()));
    if history.is_some() {
        let lang = crate::tui::Preferences::from_ui(&config.settings.ui).lang;
        eprintln!(
            "{}",
            lang.pick(
                "Reading the model and preparing the solver environment…",
                "正在读取模型并准备求解环境…"
            )
        );
    }
    let prepared = {
        let paths = paths.clone();
        let source = config.mps.clone();
        let cancel = requested_cancel.clone();
        tokio::task::spawn_blocking(move || session::prepare_model(&source, &paths, clock, &cancel))
            .await?
    };
    if prepared.is_err() {
        cancel.cancel();
        tasks.shutdown().await;
    }
    let model = prepared.with_context(|| format!("prepare {}", paths.root.display()))?;
    let mut manifest = Manifest::new(
        id,
        started,
        &model,
        &config,
        worker.as_ref().map(|w| w.manifest.clone()),
    );
    manifest.adaptive = Some(session::AdaptiveManifest {
        codex_version: codex.version.clone(),
        model: None,
        effort: config.settings.adaptive.effort.clone(),
        backend_policy: config.settings.adaptive.backends.clone(),
        network_policy: config.settings.adaptive.network.name().into(),
        prompt_hash: adaptive::freeze_prompts(&paths.adaptive, config.settings.solver.no_verify)?,
        environment: None,
    });
    if config.settings.observer.enabled {
        manifest.observer = Some(session::ObserverManifest {
            model: None,
            effort: config.settings.observer.effort.clone(),
            delay_seconds: config.settings.observer.start_delay_seconds,
            prompt_hash: observer::freeze_prompt(
                &paths,
                &config.settings.ui.language,
                config.settings.solver.no_verify,
            )?,
        });
    }
    manifest.resources.enforcement = resources.enforcement().into();
    manifest.resources.lane_cgroups = resources.lane_limits().cloned();
    session::write_config(&paths, &config)?;
    session::write_json(&paths.root.join("manifest.json"), &manifest)?;
    let model = Arc::new(model);
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts)?);
    let controller = Controller::new(id, manifest.controller.clone())?;
    let (snapshots, view) = watch::channel(controller.snapshot().clone());
    let (feedback, feedback_view) = watch::channel(None);
    let (sink, mut inbox) = EventSink::channel(clock, 64);
    let stop_verifying = cancel.child_token();
    let journal = Journal::start(paths.root.join("events.jsonl"), config.format)?;
    let solution_checks = SolutionChecks::new(
        Arc::clone(&model),
        Arc::clone(&artifacts),
        stop_verifying,
        config.budget.adaptive_threads.min(2) as usize,
    );
    let mut run = Running::new(
        controller,
        journal,
        sink.clone(),
        snapshots,
        feedback,
        history.clone(),
        solution_checks,
    );
    run.apply(Event::SessionStarted, 0, None).await?;

    #[cfg(target_os = "linux")]
    tasks.spawn(relay.serve(cancel.clone()));
    tasks.spawn(socket.serve(
        model.id,
        Arc::clone(&artifacts),
        sink.clone(),
        view.clone(),
        cancel.clone(),
    ));
    let baseline_version = manifest.baseline.as_ref().map(|b| b.version.clone());
    if let Some(mut worker) = worker {
        let solver = &config.settings.solver;
        if solver.backend == Backend::Highs && solver.inject_solutions {
            worker.injections = Some(view.clone());
        }
        worker.display = history.clone();
        tasks.spawn(backend::run(
            worker,
            paths.clone(),
            config.budget,
            Arc::clone(&artifacts),
            sink.clone(),
            Arc::clone(&resources),
            cancel.clone(),
        ));
    }
    tasks.spawn(write_status(paths.status(), view.clone(), cancel.clone()));
    if config.settings.observer.enabled {
        tasks.spawn(
            Observer {
                install: codex.clone(),
                paths: paths.clone(),
                config: Arc::clone(&config),
                snapshots: view.clone(),
                events: ObserverSink(sink.clone()),
                clock,
                cancel: cancel.clone(),
                resources: Arc::clone(&resources),
                terminal: history.is_some(),
            }
            .run(),
        );
    }
    // The display is not part of the solve: it outlives it until the user closes it.
    let close_display = CancellationToken::new();
    let _close_display = close_display.clone().drop_guard();
    let (saved, ready) = watch::channel(false);
    let display = history.map(|history| {
        let live = crate::tui::Live {
            paths: paths.clone(),
            config: Arc::clone(&config),
            snapshots: view.clone(),
            saved: ready,
            history,
            clock,
            stop: close_display.clone(),
            request_cancel: requested_cancel.clone(),
        };
        tokio::task::spawn_blocking(move || crate::tui::run(live))
    });
    {
        let config = Arc::clone(&config);
        let paths = paths.clone();
        let resources = Arc::clone(&resources);
        let stop = cancel.child_token();
        let sink = sink.clone();
        let model = model.id;
        let source_store = Arc::clone(&artifacts);
        tasks.spawn(async move {
            let prepared = tokio::select! {
                biased;
                _ = stop.cancelled() => None,
                result = startup.ready(&config, model) => Some(result),
            };
            let Some(prepared) = prepared else {
                let _ = sink
                    .event(Event::LaneExited {
                        lane: Lane::Adaptive,
                        exit: LaneExit {
                            kind: LaneExitKind::Cancelled,
                            native_status: None,
                            detail: None,
                        },
                    })
                    .await;
                return;
            };
            match prepared {
                Ok(environment) => {
                    Adaptive {
                        install: codex,
                        environment,
                        paths,
                        config,
                        baseline_version,
                        sink,
                        snapshots: view,
                        feedback: feedback_view,
                        stop,
                        resources,
                    }
                    .run(bindings, solves, source_store)
                    .await
                }
                Err(error) => {
                    let message = format!("{error:#}");
                    eprintln!("adaptive environment: {message}");
                    let exit = LaneExit {
                        kind: LaneExitKind::Failed,
                        native_status: None,
                        detail: Some(message),
                    };
                    let _ = sink
                        .event(Event::LaneExited {
                            lane: Lane::Adaptive,
                            exit,
                        })
                        .await;
                }
            }
        });
    }

    run.drive(&mut inbox, requested_cancel).await?;
    if run.controller.snapshot().proof_finished_ms.is_some() {
        close_display.cancel();
    }
    sink.close_claims();
    cancel.cancel();
    run.drain(&mut inbox, &mut tasks).await?;
    if let Some(primal) = run.controller.snapshot().effective.primal {
        let artifacts = Arc::clone(&artifacts);
        tokio::task::spawn_blocking(move || artifacts.publish_best(primal.solution.artifact_id))
            .await??;
    }
    run.apply(Event::FinalizationCompleted, clock.elapsed(), None)
        .await?;
    let mut result = run
        .controller
        .result()
        .context("controller finished without a result")?;
    result.baseline.backend = manifest.baseline.as_ref().map(|b| b.name.clone());
    if let Some(adaptive) = &mut manifest.adaptive {
        adaptive.model = run.controller.snapshot().adaptive_model.clone();
        adaptive.environment = std::fs::File::open(paths.adaptive.join("environment.json"))
            .ok()
            .and_then(|file| serde_json::from_reader(file).ok());
    }
    if let Some(observer) = &mut manifest.observer {
        observer.model = run.controller.snapshot().observer_model.clone();
    }
    let final_status = Status::from_snapshot(run.controller.snapshot());
    let jsonl = run.journal.finish().await?;

    let root = paths.root.clone();
    let output = config.output.clone();
    let (result, export_error) = tokio::task::spawn_blocking(move || {
        // All model readers and proof checks have stopped. Release snapshots
        // before publishing the result, even if the TUI remains open.
        staged.finish(&model.summary);
        session::write_json(&paths.status(), &final_status)?;
        session::write_json(&paths.root.join("manifest.json"), &manifest)?;
        let result_path = paths.root.join("result.json");
        session::write_json(&result_path, &result)
            .with_context(|| format!("save primary result {}", result_path.display()))?;
        // A completed Controller snapshot alone does not mean this file exists.
        saved.send_replace(true);
        // An optional copy must never suppress a committed result, including
        // the terminal event on an otherwise healthy JSONL stream.
        let export_error = output.filter(|path| *path != result_path).and_then(|path| {
            session::check_export(&config.mps, &path)
                .and_then(|()| {
                    session::write_json(&path, &result)
                        .with_context(|| format!("write {}", path.display()))
                })
                .err()
        });
        Ok::<_, anyhow::Error>((result, export_error))
    })
    .await??;
    if let Some(jsonl) = jsonl {
        jsonl.finish(&result).await;
    }
    if let Err(error) = crate::agent::Environment::finish_imports(&root, &host_python).await {
        eprintln!("Mathlib cache maintenance: {error:#}");
    }
    if let Some(display) = display {
        // Results are on disk; the finished screen stays until the user quits.
        if let Ok(Err(error)) = display.await {
            eprintln!("terminal display: {error:#}");
        }
    }
    Ok(RunOutcome {
        root,
        result,
        export_error,
    })
}

async fn write_status(
    path: PathBuf,
    snapshots: watch::Receiver<SolveSnapshot>,
    cancel: CancellationToken,
) {
    let mut interval = tokio::time::interval(Duration::from_millis(500));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last = None;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = interval.tick() => {
                let status = {
                    let current = snapshots.borrow();
                    if last == Some(current.last_event) { continue }
                    last = Some(current.last_event);
                    Status::from_snapshot(&current)
                };
                let path = path.clone();
                let result = tokio::task::spawn_blocking(move || session::write_json(&path, &status)).await;
                if let Ok(Err(error)) = result {
                    eprintln!("write live status: {error:#}");
                }
            }
        }
    }
}

#[derive(Serialize)]
struct Status {
    objective_sense: ObjectiveSense,
    baseline: LaneView,
    adaptive: LaneView,
    snapshot: AdaptiveStatus,
}

#[derive(Serialize)]
struct LaneView {
    status: LaneStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    goal: Option<rift_core::state::AdaptiveGoalState>,
    primal_bound: Option<Finite>,
    dual_bound: Option<Finite>,
    dual_trust: Option<TrustLevel>,
}

impl From<&LaneState> for LaneView {
    fn from(lane: &LaneState) -> Self {
        Self {
            status: lane.status,
            goal: lane.goal.clone(),
            primal_bound: lane.primal.map(|p| p.bound.value),
            dual_bound: lane.dual.map(|d| d.value),
            dual_trust: lane.dual.map(|d| d.trust),
        }
    }
}

impl Status {
    fn from_snapshot(snapshot: &SolveSnapshot) -> Self {
        Self {
            objective_sense: snapshot.objective_sense,
            baseline: (&snapshot.baseline).into(),
            adaptive: (&snapshot.adaptive).into(),
            snapshot: snapshot.adaptive_status(),
        }
    }
}
