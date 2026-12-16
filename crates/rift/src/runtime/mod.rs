mod driver;
#[cfg(target_os = "linux")]
mod linux;
pub mod process;
pub mod proof_updates;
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
    let id = SessionId(uuid::Uuid::new_v4());
    let cancel = CancellationToken::new();
    let _cleanup = cancel.clone().drop_guard();
    let resources = Resources::prepare(id, config.budget.threads);
    // Check immutable deployment files at preflight, before the shared solve clock.
    let private_state = crate::verification::private_temp()?;
    let loaded = crate::verification::Engine::load(
        &config.settings.verification,
        resources.clone(),
        private_state.path().join("state"),
    )
    .and_then(|engine| {
        engine.require_library(&worker.manifest)?;
        Ok(engine)
    });
    let clock = Clock::start(config.budget.time_limit);
    let paths = SessionPaths::create(
        &data_dir()?,
        id,
        config
            .mps
            .extension()
            .is_some_and(|extension| extension == "gz"),
    )?;
    let mut tasks = JoinSet::new();
    let solver_env = loaded
        .as_ref()
        .ok()
        .filter(|_| {
            config
                .settings
                .adaptive
                .backends
                .allows("cp-sat", config.settings.solver.backend)
                && !crate::bootstrap::using_fixtures()
        })
        .cloned();
    if let Some(engine) = &solver_env {
        tasks.spawn(
            engine
                .clone()
                .warm_ortools(paths.root.join("ortools-warmup.json"), cancel.clone()),
        );
    }
    let prepared = {
        let paths = paths.clone();
        let source = config.mps.clone();
        let cancel = requested_cancel.clone();
        tokio::task::spawn_blocking(move || session::prepare_model(&source, &paths, clock, &cancel))
            .await?
    };
    let model = prepared.with_context(|| format!("prepare {}", paths.root.display()))?;
    let mut manifest = Manifest::new(id, &model, &config, worker.manifest.clone());
    if let Ok(engine) = &loaded {
        manifest.proof_policy = Some(engine.policy_manifest());
    }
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
            prompt_hash: observer::freeze_prompt(&paths, &config.settings.ui.language)?,
        });
    }
    manifest.resources.enforcement = resources.enforcement().into();
    session::write_config(&paths, &config)?;
    session::write_json(&paths.root.join("manifest.json"), &manifest)?;
    let model = Arc::new(model);
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts)?);
    let mut controller = Controller::new(id, manifest.controller.clone())?;
    if let Some(policy) = &manifest.proof_policy {
        controller.set_proof_policy(rift_core::ArtifactId::of(&serde_json::to_vec(policy)?))?;
    }
    if let Some(text) = &config.settings.solver.gap_text {
        controller.set_gap_decimal(text)?;
    }
    let history = crate::tui::enabled(&config).then(|| Arc::new(crate::tui::History::default()));
    let (snapshots, view) = watch::channel(controller.snapshot().clone());
    let (feedback, feedback_view) = watch::channel(None);
    let (sink, mut inbox) = EventSink::channel(clock, 64);
    let tui_proof = history.as_ref().map(|_| sink.proof_updates.subscribe());
    let proof_updates = config
        .settings
        .observer
        .enabled
        .then(|| sink.proof_updates.subscribe());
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

    let mut socket = ReportSocket::bind()?;
    let finished = socket.finished.clone();
    let socket_path = socket.path().to_owned();
    match loaded {
        Ok(engine) => {
            let private = paths.proof_paths()?;
            std::fs::create_dir(paths.root.join("public"))?;
            let service_socket = ReportSocket::bind()?;
            let endpoint = service_socket.path().to_owned();
            let broker = Arc::new(crate::broker::Broker::new(
                engine.clone(),
                paths.root.join("broker"),
                &config,
            ));
            socket.broker = Some(broker.clone());
            #[cfg(target_os = "linux")]
            {
                let relay =
                    crate::ipc_relay::Relay::create(private.report_mailbox(), endpoint.clone())?;
                tasks.spawn(relay.serve(cancel.clone()));
            }
            let service = crate::proof_service::Service::new(
                paths.clone(),
                engine.clone(),
                broker,
                artifacts.clone(),
                sink.clone(),
                view.clone(),
            );
            tasks.spawn(service.clone().serve(service_socket, cancel.clone()));
            run.apply(
                Event::ProofStarted { independent: true },
                clock.elapsed(),
                None,
            )
            .await?;
            eprintln!(
                "Proof enabled, native={}, CP-SAT={}, numeric HiGHS={}",
                engine.settings.native, engine.settings.cp_sat, engine.settings.highs_numeric
            );
            session::write_json(&private.root.join("capabilities.json"), &engine.settings)?;
            tasks.spawn(
                crate::agent::proof::Proof {
                    install: codex.clone(),
                    paths: paths.clone(),
                    private,
                    service,
                    config: config.clone(),
                    engine,
                    uv: uv.clone(),
                    socket: endpoint,
                    model: model.id,
                    sink: sink.clone(),
                    stop: cancel.child_token(),
                }
                .run(),
            );
        }
        Err(e) => {
            eprintln!(
                "Proof unavailable ({e:#}). Only native Baseline evidence can close this run."
            );
            run.apply(
                Event::ProofExited {
                    detail: Some(format!("{e:#}")),
                },
                clock.elapsed(),
                None,
            )
            .await?;
        }
    }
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
        cancel.clone(),
    ));
    tasks.spawn(write_status(paths.status(), view.clone(), cancel.clone()));
    if let Some(proof_updates) = proof_updates {
        tasks.spawn(
            Observer {
                proof_updates,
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
    let display = history.zip(tui_proof).map(|(history, proof_updates)| {
        let live = crate::tui::Live {
            paths: paths.clone(),
            config: Arc::clone(&config),
            snapshots: view.clone(),
            history,
            proof_updates,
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
        tasks.spawn(async move {
            let prepared = {
                let paths = paths.clone();
                let config = Arc::clone(&config);
                let prepare_stop = stop.clone();
                tokio::task::spawn_blocking(move || {
                    let mut env = Environment::adaptive(
                        &paths,
                        &config,
                        model,
                        &socket_path,
                        &uv,
                        &prepare_stop,
                    )?;
                    if let Some(engine) = &solver_env {
                        env.use_ortools(engine)?;
                    }
                    Ok::<_, anyhow::Error>(env)
                })
                .await
            };
            if stop.is_cancelled() {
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
                        stop,
                        finished,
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
        crate::verification::export(&paths, &result)?;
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
