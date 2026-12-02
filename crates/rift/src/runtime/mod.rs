mod driver;
#[cfg(target_os = "linux")]
mod linux;
pub mod process;
pub mod resources;
#[cfg(test)]
mod sandbox_tests;
mod verification;

use self::{driver::Running, verification::Verifier};
use crate::{
    agent::{
        Environment,
        adaptive::{self, Adaptive},
        auth::Installation,
        observer::{self, Observer},
    },
    artifact::ArtifactStore,
    backend::{self, Worker},
    config::{SolveConfig, data_dir},
    ipc::ReportSocket,
    journal::Journal,
    session::{self, Manifest, SessionPaths},
};
use anyhow::{Context, Result};
use resources::{Resources, Role};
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

pub struct RunOutcome {
    pub root: PathBuf,
    pub result: SolveResult,
}

pub async fn solve(
    config: SolveConfig,
    worker: Worker,
    codex: Installation,
    uv: PathBuf,
    requested_cancel: CancellationToken,
) -> Result<RunOutcome> {
    let config = Arc::new(config);
    let clock = Clock::start(config.budget.time_limit);
    let id = SessionId(uuid::Uuid::new_v4());
    let cancel = CancellationToken::new();
    let _cleanup = cancel.clone().drop_guard();
    let resources = Resources::prepare(id, config.budget.threads, &cancel);
    let paths = SessionPaths::create(
        &data_dir()?,
        id,
        config
            .mps
            .extension()
            .is_some_and(|extension| extension == "gz"),
    )?;
    let prepared = {
        let paths = paths.clone();
        let source = config.mps.clone();
        let cancel = requested_cancel.clone();
        tokio::task::spawn_blocking(move || session::prepare_model(&source, &paths, clock, &cancel))
            .await?
    };
    let model = prepared.with_context(|| format!("prepare {}", paths.root.display()))?;
    let mut manifest = Manifest::new(id, &model, &config, worker.manifest.clone());
    manifest.adaptive = Some(session::AdaptiveManifest {
        codex_version: codex.version.clone(),
        model: None,
        effort: config.settings.adaptive.effort.clone(),
        backend_policy: config.settings.adaptive.backends.clone(),
        network_policy: config.settings.adaptive.network.name().into(),
        prompt_hash: adaptive::freeze_prompts(&paths.adaptive)?,
        environment: None,
    });
    if config.settings.observer.enabled {
        manifest.observer = Some(session::ObserverManifest {
            model: None,
            effort: config.settings.observer.effort.clone(),
            delay_seconds: config.settings.observer.start_delay_seconds,
            prompt_hash: observer::freeze_prompt(&paths)?,
        });
    }
    manifest.resources.enforcement = resources.enforcement().into();
    session::write_config(&paths, &config)?;
    session::write_json(&paths.root.join("manifest.json"), &manifest)?;
    let model = Arc::new(model);
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts)?);
    let controller = Controller::new(id, manifest.controller.clone())?;
    let history = crate::tui::enabled(&config).then(|| Arc::new(crate::tui::History::default()));
    let (snapshots, view) = watch::channel(controller.snapshot().clone());
    let (feedback, feedback_view) = watch::channel(None);
    let (sink, mut inbox) = EventSink::channel(clock, 64);
    let stop_verifying = cancel.child_token();
    let journal = Journal::start(paths.root.join("events.jsonl"), config.format)?;
    let verifier = Verifier::new(
        Arc::clone(&model),
        Arc::clone(&artifacts),
        stop_verifying,
        config.budget.threads.min(2) as usize,
    );
    let mut run = Running::new(
        controller,
        journal,
        sink.clone(),
        snapshots,
        feedback,
        history.clone(),
        verifier,
    );
    run.apply(Event::SessionStarted, 0, None).await?;

    let socket = ReportSocket::bind()?;
    let socket_path = socket.path().to_owned();
    let mut tasks = JoinSet::new();
    #[cfg(target_os = "linux")]
    {
        let relay = crate::ipc_relay::Relay::create(paths.report_mailbox(), socket_path.clone())?;
        tasks.spawn(relay.serve(cancel.clone()));
    }
    tasks.spawn(socket.serve(
        model.id,
        Arc::clone(&artifacts),
        sink.clone(),
        view.clone(),
        cancel.clone(),
    ));
    let baseline_version = worker.manifest.version.clone();
    tasks.spawn(backend::run(
        worker,
        paths.clone(),
        config.budget,
        Arc::clone(&artifacts),
        sink.clone(),
        Arc::clone(&resources),
    ));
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
                cancel: resources.control(Role::Observer).cancel,
                resources: Arc::clone(&resources),
                terminal: history.is_some(),
            }
            .run(),
        );
    }
    if let Some(limit) = config.budget.token_limit {
        tasks.spawn(stop_agents_at_limit(
            view.clone(),
            limit,
            Arc::clone(&resources),
            cancel.clone(),
        ));
    }
    // The display is not part of the solve: it outlives it until the user closes it.
    let close_display = CancellationToken::new();
    let _close_display = close_display.clone().drop_guard();
    let display = history.map(|history| {
        let live = crate::tui::Live {
            paths: paths.clone(),
            config: Arc::clone(&config),
            snapshots: view.clone(),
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
        let cancel = resources.control(Role::Adaptive).cancel;
        let sink = sink.clone();
        let model = model.id;
        tasks.spawn(async move {
            let prepared = {
                let paths = paths.clone();
                let config = Arc::clone(&config);
                let prepare_cancel = cancel.clone();
                tokio::task::spawn_blocking(move || {
                    Environment::adaptive(
                        &paths,
                        &config,
                        model,
                        &socket_path,
                        &uv,
                        &prepare_cancel,
                    )
                })
                .await
            };
            if cancel.is_cancelled() {
                let kind = if resources.control(Role::Adaptive).limited() {
                    LaneExitKind::ResourceLimited
                } else {
                    LaneExitKind::Cancelled
                };
                let _ = sink
                    .event(Event::LaneExited {
                        lane: Lane::Adaptive,
                        exit: LaneExit {
                            kind,
                            native_status: None,
                            detail: None,
                        },
                    })
                    .await;
                return;
            }
            match prepared {
                Ok(Ok(environment)) => {
                    Adaptive {
                        install: codex,
                        environment,
                        paths,
                        config,
                        baseline_version,
                        sink,
                        snapshots: view,
                        feedback: feedback_view,
                        cancel,
                        resources,
                    }
                    .run()
                    .await
                }
                error => {
                    let message = match error {
                        Ok(Err(error)) => format!("{error:#}"),
                        Err(error) => error.to_string(),
                        Ok(Ok(_)) => unreachable!(),
                    };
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
    result.baseline.backend = Some(manifest.baseline.name.clone());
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
    let result = tokio::task::spawn_blocking(move || {
        session::write_json(&paths.status(), &final_status)?;
        session::write_json(&paths.root.join("manifest.json"), &manifest)?;
        let result_path = paths.root.join("result.json");
        session::write_json(&result_path, &result)?;
        if let Some(path) = output
            && path != result_path
        {
            session::write_json(&path, &result)?;
        }
        Ok::<_, anyhow::Error>(result)
    })
    .await??;
    if let Some(jsonl) = jsonl {
        jsonl.finish(&result).await;
    }
    if let Some(display) = display {
        // Results are on disk; the finished screen stays until the user quits.
        if let Ok(Err(error)) = display.await {
            eprintln!("terminal display: {error:#}");
        }
    }
    Ok(RunOutcome { root, result })
}

async fn stop_agents_at_limit(
    mut snapshots: watch::Receiver<SolveSnapshot>,
    limit: u64,
    resources: Arc<Resources>,
    cancel: CancellationToken,
) {
    loop {
        let statistics = snapshots.borrow_and_update().statistics;
        if statistics
            .adaptive_tokens
            .saturating_add(statistics.observer_tokens)
            >= limit
        {
            resources.control(Role::Adaptive).limit();
            resources.control(Role::Observer).limit();
            return;
        }
        tokio::select! {
            _ = cancel.cancelled() => return,
            changed = snapshots.changed() => if changed.is_err() { return },
        }
    }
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
    primal_bound: Option<Finite>,
    dual_bound: Option<Finite>,
    dual_trust: Option<TrustLevel>,
}

impl From<&LaneState> for LaneView {
    fn from(lane: &LaneState) -> Self {
        Self {
            status: lane.status,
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
