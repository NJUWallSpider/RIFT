#[cfg(target_os = "linux")]
mod linux;
pub mod process;
pub mod resources;

use crate::{
    agent::{
        Environment,
        adaptive::{self, Adaptive},
        auth::Installation,
        observer::{self, Observer},
    },
    artifact::{ArtifactKind, ArtifactStore},
    backend::{self, Worker},
    config::{SolveConfig, data_dir},
    ipc::ReportSocket,
    journal::Journal,
    session::{self, Manifest, SessionPaths},
};
use anyhow::{Context, Result, bail};
use resources::{Resources, Role};
use rift_core::{
    ArtifactId, ClaimId, SessionId,
    claim::{Claim, ClaimDisposition, TrustLevel},
    controller::{AdaptiveFeedback, Controller, Effect},
    event::{AgentKind, Event, Lane, LaneExit, LaneExitKind, TokenUsage},
    model::Model,
    result::SolveResult,
    solution::Solution,
    state::{LaneState, SessionPhase, SolveSnapshot},
    verifier::{Tolerances, VerificationError, VerificationResult, verify_until},
};
use serde::Serialize;
#[cfg(test)]
use std::path::Path;
use std::{
    collections::HashMap,
    fs::File,
    io::BufReader,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{Semaphore, mpsc, oneshot, watch},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
pub struct Clock {
    start: Instant,
    deadline: Instant,
}

impl Clock {
    fn start(limit: Duration) -> Self {
        let start = Instant::now();
        // The controller uses whole milliseconds for replay; share its cutoff.
        let deadline = start + Duration::from_millis(limit.as_millis() as u64);
        Self { start, deadline }
    }

    pub fn elapsed(self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn start_time(self) -> Instant {
        self.start
    }

    pub fn remaining(self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    pub fn expired(self) -> bool {
        Instant::now() >= self.deadline
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission {
    Open,
    Reviewing,
    Closed,
}

struct Arrival {
    elapsed: u64,
    event: Event,
    respond: Option<oneshot::Sender<ClaimReceipt>>,
}

#[derive(Clone)]
pub struct EventSink {
    sender: mpsc::Sender<Arrival>,
    admission: watch::Sender<Admission>,
    pub clock: Clock,
}

pub struct ClaimReceipt {
    pub id: ClaimId,
    pub disposition: ClaimDisposition,
    pub trust: TrustLevel,
    pub detail: Option<String>,
    pub verification_error: Option<VerificationError>,
}

pub struct ObserverSink(EventSink);

impl ObserverSink {
    pub async fn started(&self) -> Result<()> {
        self.0.event(Event::ObserverStarted).await
    }

    pub async fn model(&self, model: String) -> Result<()> {
        self.0.event(Event::ObserverModelSelected { model }).await
    }

    pub async fn tokens(&self, usage: TokenUsage) -> Result<()> {
        self.0
            .event(Event::TokenUsageUpdated {
                agent: AgentKind::Observer,
                usage,
            })
            .await
    }

    pub async fn report(&self, text: String, source: &str) -> Result<()> {
        self.0
            .event(Event::ObserverReport {
                text,
                source: source.into(),
            })
            .await
    }
}

impl EventSink {
    pub async fn event(&self, event: Event) -> Result<()> {
        self.enqueue(event, None).await
    }

    pub async fn submit(&self, lane: Lane, claim: Claim) -> Result<()> {
        self.event(Event::ClaimReceived { lane, claim }).await
    }

    pub async fn claim(&self, lane: Lane, claim: Claim) -> Result<oneshot::Receiver<ClaimReceipt>> {
        let (send, receive) = oneshot::channel();
        self.enqueue(Event::ClaimReceived { lane, claim }, Some(send))
            .await?;
        Ok(receive)
    }

    async fn enqueue(
        &self,
        event: Event,
        respond: Option<oneshot::Sender<ClaimReceipt>>,
    ) -> Result<()> {
        if !matches!(event, Event::ClaimReceived { .. }) {
            let permit = self.sender.reserve().await.context("controller stopped")?;
            permit.send(Arrival {
                elapsed: self.clock.elapsed(),
                event,
                respond,
            });
            return Ok(());
        }
        let mut admission = self.admission.subscribe();
        loop {
            admission
                .wait_for(|state| *state != Admission::Reviewing)
                .await?;
            let permit = self.sender.reserve().await.context("controller stopped")?;
            // Holding a watch read lock across the synchronous send makes the
            // transition to Reviewing a barrier for previously admitted claims.
            let state = self.admission.borrow();
            match *state {
                Admission::Open => {
                    permit.send(Arrival {
                        elapsed: self.clock.elapsed(),
                        event,
                        respond,
                    });
                    return Ok(());
                }
                Admission::Closed => bail!("session is finalizing"),
                Admission::Reviewing => {}
            }
        }
    }
}

pub struct RunOutcome {
    pub root: PathBuf,
    pub result: SolveResult,
}

pub struct SandboxDiagnostic {
    pub executable_policy: Result<()>,
}

#[cfg(test)]
enum SandboxFixture {
    #[cfg(target_os = "linux")]
    LinuxTools(PathBuf),
    HighsSource,
    Online,
    ResearchPackages,
    OpenPackages,
}

pub async fn probe_sandbox() -> Result<SandboxDiagnostic> {
    probe_sandbox_inner(
        #[cfg(test)]
        None,
    )
    .await
}

async fn probe_sandbox_inner(
    #[cfg(test)] fixture: Option<SandboxFixture>,
) -> Result<SandboxDiagnostic> {
    use clap::Parser;
    use rift_core::state::ControllerConfig;
    let temp = tempfile::tempdir_in("/tmp")?;
    let id = SessionId(uuid::Uuid::new_v4());
    let paths = SessionPaths::create(temp.path(), id)?;
    let model_path = paths.model();
    std::fs::write(
        &model_path,
        b"NAME RIFT_PROBE\nROWS\n N OBJ\nCOLUMNS\n X OBJ 1\nENDATA\n",
    )?;
    #[cfg(test)]
    let (profile, network) = match fixture.as_ref() {
        Some(SandboxFixture::OpenPackages) => ("open", "packages-only"),
        Some(SandboxFixture::ResearchPackages) => ("research", "packages-only"),
        Some(SandboxFixture::Online) => ("performance", "on"),
        _ => ("research", "off"),
    };
    #[cfg(not(test))]
    let (profile, network) = ("research", "off");
    let args = [
        "rift",
        model_path
            .to_str()
            .context("probe model path is not UTF-8")?,
        "--profile",
        profile,
        "--network",
        network,
        "--no-tui",
        "--resource-mode",
        "best-effort",
    ];
    #[cfg(test)]
    let args = args
        .into_iter()
        .chain(matches!(fixture, Some(SandboxFixture::HighsSource)).then_some("--highs-source"));
    let args = crate::cli::Cli::try_parse_from(args)?;
    let config = crate::config::Settings::default().resolve(args.solve)?;
    let model = rift_core::mps::parse_path(&model_path)?;
    let install = Installation::locate_in(temp.path().join("codex")).await?;
    let mock_auth = install.home.join("mock-auth.json");
    let journal = paths.root.join("events.jsonl");
    let misplaced_tool = install.home.join("unauthorized-solver");
    std::fs::write(&mock_auth, b"{}")?;
    std::fs::write(&journal, b"sandbox fixture\n")?;
    let cancel = CancellationToken::new();
    let _stop = cancel.clone().drop_guard();
    let resources = Resources::prepare(
        id,
        config.budget,
        config.settings.resources.enforcement,
        &cancel,
    )?;
    let controller = Controller::new(
        id,
        ControllerConfig {
            model_id: model.id,
            objective_sense: model.sense,
            relative_gap_limit: config.gap_limit,
            time_limit_ms: 10_000,
            tolerances: Tolerances::default(),
            trust_policy: config.trust_policy,
        },
    )?;
    let (_snapshots, view) = watch::channel(controller.snapshot().clone());
    let (sender, _inbox) = mpsc::channel(8);
    let (admission, _) = watch::channel(Admission::Open);
    let sink = EventSink {
        sender,
        admission,
        clock: Clock::start(Duration::from_secs(10)),
    };
    let socket = ReportSocket::bind()?;
    #[cfg(target_os = "linux")]
    let relay = crate::ipc_relay::Relay::create(
        paths.report_mailbox(),
        socket.path().to_owned(),
        config.budget.disk_bytes,
    )?;
    let environment = Environment::adaptive(&paths, &config, model.id, socket.path(), &cancel)?;
    std::fs::copy(&environment.report, &misplaced_tool)?;
    let artifacts = Arc::new(ArtifactStore::new(&paths.artifacts, 1 << 20)?);
    let ipc = tokio::spawn(socket.serve(model.id, artifacts, sink, view, cancel.clone()));
    #[cfg(target_os = "linux")]
    let relay = tokio::spawn(relay.serve(cancel.clone()));
    let mut command = environment.command(&install)?;
    command.env("RIFT_DOCTOR_PRIVATE", "sandbox fixture");
    let client = crate::agent::codex::Client::start(
        command,
        &paths.adaptive.join("transcript.jsonl"),
        &paths.adaptive.join("stderr.log"),
        &resources,
        Role::Adaptive,
    )
    .await?;
    let verified = async {
        client.initialize().await?;
        #[cfg(test)]
        {
            let effective = client
                .request(
                    "config/read",
                    serde_json::json!({"cwd": paths.workspace, "includeLayers": false}),
                )
                .await?;
            let expected = if network == "on" { "live" } else { "disabled" };
            anyhow::ensure!(
                effective["config"]["web_search"].as_str() == Some(expected),
                "Codex Web Search must be {expected} with network policy {network}"
            );
        }
        environment.check(&client, &paths).await?;
        for (operation, path) in [("read", mock_auth), ("write", journal)] {
            let path = path.to_str().context("probe path is not UTF-8")?;
            environment
                .probe(&client, &["sandbox-probe", operation, path], false)
                .await?;
        }
        environment
            .probe(
                &client,
                &["sandbox-probe", "env-unset", "RIFT_DOCTOR_PRIVATE"],
                true,
            )
            .await?;
        #[cfg(test)]
        match fixture.as_ref() {
            #[cfg(target_os = "linux")]
            Some(SandboxFixture::LinuxTools(unapproved)) => {
                probe_linux_toolchain(&environment, &client, unapproved).await?;
            }
            Some(SandboxFixture::HighsSource) => {
                probe_highs_source(&environment, &client).await?;
            }
            Some(SandboxFixture::ResearchPackages) => {
                probe_research_packages(&environment, &client).await?;
            }
            Some(SandboxFixture::OpenPackages) => {
                probe_open_packages(&environment, &client).await?;
            }
            Some(SandboxFixture::Online) | None => {}
        }
        Ok(())
    }
    .await;
    let executable_policy = if verified.is_ok() {
        environment
            .probe_command(&client, &misplaced_tool, &["--version"], false)
            .await
    } else {
        Err(anyhow::anyhow!(
            "sandbox did not pass filesystem and network probes"
        ))
    };
    let stopped = client.stop().await;
    cancel.cancel();
    ipc.await?;
    #[cfg(target_os = "linux")]
    relay.await?;
    let verified = verified.and(stopped);
    #[cfg(test)]
    if fixture.is_some()
        && verified.is_err()
        && let Ok(stderr) = std::fs::read_to_string(paths.adaptive.join("stderr.log"))
    {
        eprintln!("Sandbox fixture App Server stderr\n{stderr}");
    }
    verified?;
    Ok(SandboxDiagnostic { executable_policy })
}

#[cfg(test)]
async fn probe_highs_source(
    environment: &Environment,
    client: &crate::agent::codex::Client,
) -> Result<()> {
    let source = environment
        .highs_source
        .as_ref()
        .context("expected the HiGHS source")?;
    let cmake_file = source.path.join("CMakeLists.txt");
    let model_file = environment.input.join("model.mps");
    environment
        .probe(
            client,
            &[
                "sandbox-probe",
                "write",
                cmake_file.to_str().context("source path is not UTF-8")?,
            ],
            false,
        )
        .await?;
    environment
        .probe_command_until(
            client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                r#"
cp -R "$1" highs
chmod -R u+w highs
printf '\n# sandbox copy\n' >> highs/CMakeLists.txt
cmake -S highs -B build \
    -DBUILD_TESTING=OFF -DBUILD_EXAMPLES=OFF -DHIPO=OFF -DFAST_BUILD=ON \
    -DCMAKE_INTERPROCEDURAL_OPTIMIZATION=OFF > configure.log 2>&1 || {
    tail -20 configure.log >&2
    exit 1
}
cmake --build build --target highs-bin --parallel 2 > build.log 2>&1 || {
    tail -20 build.log >&2
    exit 1
}
./build/bin/highs --version
./build/bin/highs "$2" > solve.log 2>&1 || {
    tail -12 solve.log >&2
    exit 1
}
grep -Ei 'model status[[:space:]]*:[[:space:]]*optimal' solve.log
"#,
                "build-highs",
                source.path.to_str().context("source path is not UTF-8")?,
                model_file.to_str().context("model path is not UTF-8")?,
            ],
            true,
            600_000,
        )
        .await
}

#[cfg(test)]
async fn probe_research_packages(
    environment: &Environment,
    client: &crate::agent::codex::Client,
) -> Result<()> {
    environment
        .probe_command_until(
            client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                r#"
for name in pyscipopt ortools; do
    if rift package install "$name" > package.log 2>&1; then
        printf '%s was installed despite the research profile\n' "$name" >&2
        exit 1
    fi
    grep -F "package $name is outside this session's catalog" package.log
done
"#,
            ],
            true,
            90_000,
        )
        .await
}

#[cfg(test)]
async fn probe_open_packages(
    environment: &Environment,
    client: &crate::agent::codex::Client,
) -> Result<()> {
    for name in [
        "scipy",
        "numba",
        "sympy",
        "networkx",
        "highspy",
        "pyscipopt",
        "ortools",
    ] {
        environment
            .probe_command_until(
                client,
                &environment.report,
                &["package", "install", name],
                true,
                180_000,
            )
            .await?;
        eprintln!("Installed {name} in the offline sandbox");
    }
    environment
        .probe_command_until(
            client,
            Path::new("/usr/bin/python3"),
            &["-c", include_str!("../../tests/offline_toolkit.py")],
            true,
            120_000,
        )
        .await
}

#[cfg(all(test, target_os = "linux"))]
async fn probe_linux_toolchain(
    environment: &Environment,
    client: &crate::agent::codex::Client,
    unapproved: &Path,
) -> Result<()> {
    let path = unapproved.to_str().context("probe path is not UTF-8")?;
    environment
        .probe(client, &["sandbox-probe", "read", path], false)
        .await?;
    environment
        .probe_command(client, unapproved, &[], false)
        .await?;
    environment
        .probe_command(
            client,
            Path::new("/usr/bin/python3"),
            &[
                "-I",
                "-c",
                "import ctypes, sqlite3, ssl; import importlib.util; assert importlib.util.find_spec('rift_private_test_fixture') is None",
            ],
            true,
        )
        .await?;
    environment
        .probe_command_until(
            client,
            Path::new("/bin/sh"),
            &[
                "-ec",
                r#"
cat > sandbox-test.cpp <<'CPP'
#include <iostream>
int main() { std::cout << "RIFT compiler fixture\n"; }
CPP
cat > CMakeLists.txt <<'CMAKE'
cmake_minimum_required(VERSION 3.16)
project(RiftProbe LANGUAGES CXX)
add_executable(sandbox-test sandbox-test.cpp)
CMAKE
if ! cmake -S . -B build > cmake.log 2>&1; then
    grep -Ei 'fatal error|not found|cannot|no such file|permission denied|error:' cmake.log | tail -4 >&2
    exit 1
fi
cmake --build build
./build/sandbox-test
"#,
            ],
            true,
            15_000,
        )
        .await?;
    let bin = environment
        .report
        .parent()
        .context("directory containing report tool")?;
    environment
        .probe_command(client, &bin.join("highs"), &["--version"], true)
        .await?;
    environment
        .probe_command_until(
            client,
            &environment.report,
            &["package", "install", "networkx"],
            true,
            45_000,
        )
        .await?;
    environment
        .probe_command(
            client,
            Path::new("/usr/bin/python3"),
            &[
                "-c",
                "import networkx; assert networkx.path_graph(3).number_of_nodes() == 3",
            ],
            true,
        )
        .await
}

pub async fn solve(
    config: SolveConfig,
    worker: Worker,
    codex: Installation,
    requested_cancel: CancellationToken,
) -> Result<RunOutcome> {
    let config = Arc::new(config);
    let clock = Clock::start(config.budget.time_limit);
    let id = SessionId(uuid::Uuid::new_v4());
    let cancel = CancellationToken::new();
    let _cleanup = cancel.clone().drop_guard();
    let resources = Resources::prepare(
        id,
        config.budget,
        config.settings.resources.enforcement,
        &cancel,
    )?;
    let paths = SessionPaths::create(&data_dir()?, id)?;
    let prepared = {
        let paths = paths.clone();
        let source = config.mps.clone();
        let disk = config.budget.disk_bytes;
        let cancel = requested_cancel.clone();
        tokio::task::spawn_blocking(move || {
            session::prepare_model(&source, &paths, disk, clock, &cancel)
        })
        .await?
    };
    let (model, bytes) = prepared.with_context(|| format!("prepare {}", paths.root.display()))?;
    let mut manifest = Manifest::new(id, &model, &config, worker.manifest.clone());
    manifest.adaptive = Some(session::AdaptiveManifest {
        codex_version: codex.version.clone(),
        model: None,
        effort: config.settings.adaptive.effort.clone(),
        backend_policy: config.settings.adaptive.backends.clone(),
        network_policy: config.settings.adaptive.network,
        trust_agent: config.settings.solver.trust_agent,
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
    let artifacts = Arc::new(ArtifactStore::new(
        &paths.artifacts,
        config.budget.disk_bytes - bytes,
    )?);
    let controller = Controller::new(id, manifest.controller.clone())?;
    let history = crate::tui::enabled(&config).then(|| Arc::new(crate::tui::History::default()));
    let (snapshots, view) = watch::channel(controller.snapshot().clone());
    let (feedback, feedback_view) = watch::channel(None);
    let (sender, mut inbox) = mpsc::channel(64);
    let (admission, _) = watch::channel(Admission::Open);
    let sink = EventSink {
        sender,
        admission,
        clock,
    };
    let stop_verifying = cancel.child_token();
    let journal = Journal::start(paths.root.join("events.jsonl"), config.format)?;
    let verifier = Verifier {
        model: Arc::clone(&model),
        artifacts: Arc::clone(&artifacts),
        tolerances: manifest.controller.tolerances,
        cancel: stop_verifying,
        concurrency: Arc::new(Semaphore::new(config.budget.threads.min(2) as usize)),
        tasks: JoinSet::new(),
    };
    let mut run = Running {
        controller,
        journal,
        sink: sink.clone(),
        snapshots,
        feedback,
        history: history.clone(),
        verifier,
        replies: HashMap::new(),
    };
    run.apply(Event::SessionStarted, 0, None).await?;

    let socket = ReportSocket::bind()?;
    let socket_path = socket.path().to_owned();
    let mut tasks = JoinSet::new();
    #[cfg(target_os = "linux")]
    {
        let relay = crate::ipc_relay::Relay::create(
            paths.report_mailbox(),
            socket_path.clone(),
            config.budget.disk_bytes,
        )?;
        tasks.spawn(relay.serve(cancel.clone()));
    }
    tasks.spawn(socket.serve(
        model.id,
        Arc::clone(&artifacts),
        sink.clone(),
        view.clone(),
        cancel.clone(),
    ));
    tasks.spawn(backend::run(
        worker,
        paths.clone(),
        config.budget,
        Arc::clone(&artifacts),
        sink.clone(),
        Arc::clone(&resources),
    ));
    tasks.spawn(Arc::clone(&resources).monitor(paths.root.clone(), sink.clone(), cancel.clone()));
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
    if let Some(history) = history {
        let live = crate::tui::Live {
            paths: paths.clone(),
            config: Arc::clone(&config),
            snapshots: view.clone(),
            history,
            clock,
            stop: cancel.clone(),
            request_cancel: requested_cancel.clone(),
        };
        tasks.spawn(async move {
            if let Ok(Err(error)) = tokio::task::spawn_blocking(move || crate::tui::run(live)).await
            {
                eprintln!("terminal display: {error:#}");
            }
        });
    }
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
                    Environment::adaptive(&paths, &config, model, &socket_path, &prepare_cancel)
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
    sink.admission.send_replace(Admission::Closed);
    cancel.cancel();
    while !tasks.is_empty() || !run.verifier.tasks.is_empty() {
        tokio::select! {
            Some(arrival) = inbox.recv() => run.arrived(arrival).await?,
            _ = tasks.join_next(), if !tasks.is_empty() => {},
            _ = run.verifier.tasks.join_next(), if !run.verifier.tasks.is_empty() => {},
        }
    }
    while let Ok(arrival) = inbox.try_recv() {
        run.arrived(arrival).await?;
    }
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

struct Running {
    controller: Controller,
    journal: Journal,
    sink: EventSink,
    snapshots: watch::Sender<SolveSnapshot>,
    feedback: watch::Sender<Option<AdaptiveFeedback>>,
    history: Option<Arc<crate::tui::History>>,
    verifier: Verifier,
    replies: HashMap<ClaimId, oneshot::Sender<ClaimReceipt>>,
}

impl Running {
    async fn drive(
        &mut self,
        inbox: &mut mpsc::Receiver<Arrival>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let deadline = tokio::time::sleep_until(self.sink.clock.deadline.into());
        tokio::pin!(deadline);
        let mut deadline_seen = false;
        let mut cancel_seen = false;
        let mut review = None::<usize>;
        loop {
            if self.controller.snapshot().provisional.is_some() {
                let remaining = review.get_or_insert_with(|| {
                    self.sink.admission.send_replace(Admission::Reviewing);
                    inbox.len()
                });
                if *remaining == 0 && self.controller.can_commit() {
                    self.apply(Event::CommitDecision, self.sink.clock.elapsed(), None)
                        .await?;
                    if self.controller.snapshot().phase == SessionPhase::Finalizing {
                        return Ok(());
                    }
                }
            } else if review == Some(0) {
                self.sink.admission.send_replace(Admission::Open);
                review = None;
            }
            tokio::select! {
                biased;
                Some(arrival) = inbox.recv() => {
                    if let Some(remaining) = &mut review {
                        *remaining = remaining.saturating_sub(1);
                    }
                    self.arrived(arrival).await?;
                }
                _ = &mut deadline, if !deadline_seen => {
                    deadline_seen = true;
                    self.verifier.cancel.cancel();
                    self.apply(Event::DeadlineReached, self.sink.clock.elapsed(), None).await?;
                }
                _ = cancel.cancelled(), if !cancel_seen => {
                    cancel_seen = true;
                    self.verifier.cancel.cancel();
                    self.apply(Event::CancellationRequested, self.sink.clock.elapsed(), None).await?;
                }
            }
        }
    }

    async fn arrived(&mut self, arrival: Arrival) -> Result<()> {
        self.apply(arrival.event, arrival.elapsed, arrival.respond)
            .await
    }

    async fn apply(
        &mut self,
        event: Event,
        elapsed: u64,
        respond: Option<oneshot::Sender<ClaimReceipt>>,
    ) -> Result<()> {
        let envelope = self.controller.envelope(event, elapsed);
        let id = ClaimId(envelope.id.0);
        let effects = self.controller.apply(envelope.clone())?;
        self.journal
            .append(envelope, &effects, &self.controller)
            .await?;
        if let Some(history) = &self.history {
            history.record(self.controller.snapshot());
        }
        self.snapshots
            .send_replace(self.controller.snapshot().clone());
        if let Some(reply) = respond {
            self.replies.insert(id, reply);
        }
        while let Some(joined) = self.verifier.tasks.try_join_next() {
            joined.context("verification task failed")?;
        }
        for effect in effects {
            match effect {
                Effect::NotifyAdaptive { feedback } => {
                    self.feedback.send_replace(Some(feedback));
                }
                Effect::VerifySolution { claim_id, solution } => {
                    self.verifier.start(claim_id, solution, self.sink.clone());
                }
                Effect::ClaimChanged {
                    claim_id,
                    verification_error,
                    ..
                } => {
                    if let Some(reply) = self.replies.remove(&claim_id) {
                        let record = self
                            .controller
                            .claim(claim_id)
                            .context("claim response ledger entry")?;
                        let _ = reply.send(ClaimReceipt {
                            id: claim_id,
                            disposition: record.disposition,
                            trust: record.trust,
                            detail: record.detail.clone(),
                            verification_error,
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

struct Verifier {
    model: Arc<Model>,
    artifacts: Arc<ArtifactStore>,
    tolerances: Tolerances,
    cancel: CancellationToken,
    concurrency: Arc<Semaphore>,
    tasks: JoinSet<()>,
}

impl Verifier {
    fn start(&mut self, claim_id: ClaimId, artifact: ArtifactId, sink: EventSink) {
        let model = Arc::clone(&self.model);
        let artifacts = Arc::clone(&self.artifacts);
        let cancel = self.cancel.clone();
        let gate = Arc::clone(&self.concurrency);
        let tolerances = self.tolerances;
        self.tasks.spawn(async move {
            let permit = tokio::select! {
                permit = gate.acquire_owned() => permit.expect("verification semaphore is open"),
                _ = cancel.cancelled() => return,
            };
            let clock = sink.clock;
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let interrupted = || cancel.is_cancelled() || clock.expired();
                verify_artifact(&model, &artifacts, artifact, tolerances, interrupted)
            })
            .await;
            let result = match result {
                Ok(Ok(solution)) => VerificationResult::Accepted { solution },
                Ok(Err(error)) => VerificationResult::Rejected { error },
                Err(error) => VerificationResult::Rejected {
                    error: VerificationError::Decode {
                        message: format!("verification worker: {error}"),
                    },
                },
            };
            let _ = sink
                .event(Event::SolutionVerified {
                    claim_id,
                    submitted_artifact: artifact,
                    result,
                })
                .await;
        });
    }
}

fn verify_artifact(
    model: &Model,
    artifacts: &ArtifactStore,
    artifact: ArtifactId,
    tolerances: Tolerances,
    mut interrupted: impl FnMut() -> bool,
) -> Result<rift_core::verifier::VerifiedSolution, VerificationError> {
    let decode = |message: String| VerificationError::Decode { message };
    if interrupted() {
        return Err(VerificationError::Interrupted);
    }
    let file = File::open(artifacts.path(ArtifactKind::Solution, artifact))
        .map_err(|error| decode(error.to_string()))?;
    let solution =
        serde_json::from_reader(BufReader::new(file)).map_err(|error| decode(error.to_string()))?;
    let checked = verify_until(model, solution, tolerances, &mut interrupted)?;
    let quality = checked.quality;
    let model_id = checked.model_id;
    let artifact_id = artifacts
        .store_checked(Solution::dense(checked.values))
        .map_err(|error| decode(error.to_string()))?;
    Ok(rift_core::verifier::VerifiedSolution {
        model_id,
        artifact_id,
        quality,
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
    elapsed_seconds: f64,
    remaining_seconds: f64,
    objective_sense: rift_core::model::ObjectiveSense,
    baseline: LaneView,
    adaptive: LaneView,
    snapshot: SolveSnapshot,
}

#[derive(Serialize)]
struct LaneView {
    status: rift_core::state::LaneStatus,
    primal_bound: Option<rift_core::bounds::Finite>,
    dual_bound: Option<rift_core::bounds::Finite>,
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
            elapsed_seconds: snapshot.elapsed_ms as f64 / 1_000.0,
            remaining_seconds: snapshot.remaining_ms as f64 / 1_000.0,
            objective_sense: snapshot.objective_sense,
            baseline: (&snapshot.baseline).into(),
            adaptive: (&snapshot.adaptive).into(),
            snapshot: snapshot.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli::Format, framing};
    use rift_core::{
        bounds::Finite,
        claim::TrustPolicy,
        mps::parse,
        protocol::{PROTOCOL_VERSION, ReportOperation, ReportRequest, ReportResponse},
        state::ControllerConfig,
    };
    use tokio::{io::AsyncWriteExt, net::UnixStream};

    #[tokio::test]
    async fn adaptive_socket_copies_artifacts_and_acknowledges_verified_claims() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let model = Arc::new(parse(&b"ROWS\n N OBJ\nCOLUMNS\n x OBJ 3\nENDATA\n"[..])?);
        let id = SessionId(uuid::Uuid::new_v4());
        let controller = Controller::new(
            id,
            ControllerConfig {
                model_id: model.id,
                objective_sense: model.sense,
                relative_gap_limit: Finite::ZERO,
                time_limit_ms: 5_000,
                trust_policy: TrustPolicy::Conservative,
                tolerances: Tolerances::default(),
            },
        )?;
        let (snapshots, view) = watch::channel(controller.snapshot().clone());
        let (feedback, _) = watch::channel(None);
        let (sender, mut inbox) = mpsc::channel(8);
        let (admission, _) = watch::channel(Admission::Open);
        let clock = Clock::start(Duration::from_secs(5));
        let sink = EventSink {
            sender,
            admission,
            clock,
        };
        let cancel = CancellationToken::new();
        let artifacts = Arc::new(ArtifactStore::new(temp.path(), 1024 * 1024)?);
        let listener = ReportSocket::bind()?;
        let mut socket = UnixStream::connect(listener.path()).await?;
        let ipc_task = tokio::spawn(listener.serve(
            model.id,
            Arc::clone(&artifacts),
            sink.clone(),
            view,
            cancel.clone(),
        ));
        let mut run = Running {
            controller,
            journal: Journal::start(temp.path().join("test.jsonl"), Format::Json)?,
            sink,
            snapshots,
            feedback,
            history: None,
            verifier: Verifier {
                model: Arc::clone(&model),
                artifacts: Arc::clone(&artifacts),
                tolerances: Tolerances::default(),
                cancel: cancel.clone(),
                concurrency: Arc::new(Semaphore::new(1)),
                tasks: JoinSet::new(),
            },
            replies: HashMap::new(),
        };
        run.apply(Event::SessionStarted, 0, None).await?;
        run.apply(
            Event::LaneStarted {
                lane: Lane::Adaptive,
            },
            0,
            None,
        )
        .await?;
        let candidate = br#"{"schema_version":1,"format":"named_sparse","values":{"x":4}}"#;
        let candidate_id = ArtifactId::of(candidate);
        framing::write(
            &mut socket,
            &ReportRequest {
                protocol_version: PROTOCOL_VERSION,
                request_id: "test-solution".into(),
                model_id: model.id,
                operation: ReportOperation::PrimalSolution {
                    solution_bytes: candidate.len() as u64,
                },
            },
        )
        .await?;
        socket.write_all(candidate).await?;
        let claim = tokio::time::timeout(Duration::from_secs(2), inbox.recv())
            .await?
            .context("missing claim from IPC")?;
        assert_eq!(
            claim.event,
            Event::ClaimReceived {
                lane: Lane::Adaptive,
                claim: Claim::PrimalSolution {
                    solution: candidate_id
                },
            }
        );
        assert_eq!(
            std::fs::read(artifacts.path(ArtifactKind::Solution, candidate_id))?,
            candidate
        );
        run.arrived(claim).await?;
        assert!(run.controller.snapshot().effective.primal.is_none());
        let verified = tokio::time::timeout(Duration::from_secs(2), inbox.recv())
            .await?
            .context("missing original-space verification")?;
        run.arrived(verified).await?;
        let response: ReportResponse = framing::read(&mut socket)
            .await?
            .context("missing IPC reply")?;
        assert_eq!(response.request_id, "test-solution");
        assert_eq!(response.trust, Some(TrustLevel::Verified));
        assert!(response.accepted);
        let incumbent = run.controller.snapshot().effective.primal.unwrap();
        assert_eq!(incumbent.bound.value.get(), 12.0);
        assert_ne!(incumbent.solution.artifact_id, candidate_id);
        cancel.cancel();
        ipc_task.await?;
        run.journal.finish().await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires the pinned real Codex binary and OS sandbox support"]
    async fn real_codex_enforces_filesystem_network_and_report_socket() -> Result<()> {
        probe_sandbox().await?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires Codex, Linux tools, the release wheelhouse and a harmless unapproved executable fixture"]
    async fn real_codex_uses_only_granted_linux_tools() -> Result<()> {
        let fixture = std::env::var_os("RIFT_TEST_UNAPPROVED_TOOL")
            .context("set RIFT_TEST_UNAPPROVED_TOOL to the system fixture")?;
        let fixture = std::path::PathBuf::from(fixture);
        anyhow::ensure!(
            fixture.is_absolute() && fixture.is_file(),
            "invalid test fixture"
        );
        probe_sandbox_inner(Some(SandboxFixture::LinuxTools(fixture)))
            .await?
            .executable_policy
    }

    #[tokio::test]
    #[ignore = "requires the pinned Codex binary, platform sandbox and the shipped wheelhouse"]
    async fn real_codex_installs_only_approved_offline_wheels() -> Result<()> {
        probe_sandbox_inner(Some(SandboxFixture::ResearchPackages)).await?;
        eprintln!("The research profile rejected the SCIP and OR-Tools wheels");
        probe_sandbox_inner(Some(SandboxFixture::OpenPackages)).await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires the pinned Codex binary and platform sandbox"]
    async fn real_codex_starts_the_online_profile_with_live_search() -> Result<()> {
        probe_sandbox_inner(Some(SandboxFixture::Online)).await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires the pinned Codex binary, C/C++ toolchain, CMake and the shipped HiGHS source"]
    async fn real_codex_builds_a_writable_copy_of_the_frozen_highs_source() -> Result<()> {
        probe_sandbox_inner(Some(SandboxFixture::HighsSource)).await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires an OS sandbox that denies launches from unauthorized locations"]
    async fn real_codex_rejects_unauthorized_executables() -> Result<()> {
        probe_sandbox().await?.executable_policy
    }
}
