//! One resident Lean kernel per solve. No Agent directory enters its search path.
pub(crate) mod archive;
mod binding;
pub(crate) mod solver;

use crate::{
    artifact::{ArtifactKind, ArtifactStore},
    runtime::{
        EventSink,
        process::{ManagedProcess, capture_with},
        resources::{Resources, Role},
    },
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId,
    event::Event,
    proof::{GoalKind, ProofGoal, ProofStatus, ReplayOutcome},
    state::{SessionPhase, SolveSnapshot},
};
use std::{
    ffi::OsString,
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdout, Command},
    sync::watch,
};

struct Server {
    process: ManagedProcess,
    output: BufReader<ChildStdout>,
}

#[derive(Clone)]
pub(crate) struct Replay {
    worker: Arc<tokio::sync::Mutex<Option<Server>>>,
    prefix: PathBuf,
    exporter: PathBuf,
    root: PathBuf,
    imports: OsString,
    pub(crate) solvers: Arc<solver::Service>,
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn source(goal: &ProofGoal) -> String {
    goal_source(goal, crate::design::solver_only_lean())
}

fn goal_source(goal: &ProofGoal, plain: bool) -> String {
    let prop = match goal.kind {
        GoalKind::LowerBound => {
            let target = goal.target.as_deref().expect("bound target");
            // Lean does not identify (-a)/b and -(a/b) by reduction.
            // Use an outer negation, as in the normalized maximization objective.
            let magnitude = target.trim_start_matches('-').replace('/', " / ");
            let value = if target.starts_with('-') {
                format!("-({magnitude})")
            } else {
                magnitude
            };
            if plain {
                format!("∀ x, P.1 x → ({value} : ℝ) ≤ P.2 x")
            } else {
                format!("RIFT.IsLowerBound P ({value} : ℝ)")
            }
        }
        GoalKind::Infeasible if plain => "∀ x, ¬ P.1 x".into(),
        GoalKind::Unbounded if plain => "∀ b : ℝ, ∃ x, P.1 x ∧ P.2 x < b".into(),
        GoalKind::Infeasible => "RIFT.IsInfeasible P".into(),
        GoalKind::Unbounded => "RIFT.IsUnboundedBelow P".into(),
    };
    if plain {
        return format!(
            "import Mathlib.Basic.Real.Basic\ndef SparseGoal {{D : Type}} (P : (D → Prop) × (D → ℝ)) : Prop := {prop}\n"
        );
    }
    format!("import RIFT\ndef RIFT.Goal {{D : Type}} (P : RIFT.Problem D) : Prop := {prop}\n")
}

impl Replay {
    pub(crate) fn new(
        prefix: &Path,
        exporter: PathBuf,
        root: PathBuf,
        imports: &str,
        service: solver::Service,
    ) -> Result<Self> {
        let imports =
            std::env::join_paths(std::env::split_paths(imports).filter(|p| p.is_absolute()))?;
        Ok(Self {
            prefix: prefix.into(),
            exporter,
            root,
            imports,
            solvers: Arc::new(service),
            worker: Default::default(),
        })
    }

    pub(crate) fn lean(&self) -> Command {
        let mut cmd = Command::new(self.prefix.join("bin/lean"));
        cmd.current_dir(self.root.join("lean"))
            .env_clear()
            .env("PATH", self.prefix.join("bin"))
            .env("LEAN_SYSROOT", &self.prefix)
            .env("LANG", "en_US.UTF-8")
            .env("LEAN_PATH", &self.imports)
            .args(["-s", "131072", "-j2"]);
        cmd
    }

    async fn preload(&self, resources: &Resources) -> Result<Server> {
        let mut cmd = self.lean();
        cmd.arg("--run")
            .arg(self.root.join("Replay.lean"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.root.join("replay.log"))?,
            );
        let mut process = resources.spawn(cmd, Role::Adaptive)?;
        let mut output = BufReader::new(process.child.stdout.take().context("Replay stdout")?);
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(120), output.read_line(&mut line)).await??;
        ensure!(line.trim() == "ready", "Lean Replay startup failed: {line}");
        Ok(Server { process, output })
    }

    async fn prepare_goal(
        &self,
        goal: &ProofGoal,
        resources: &Resources,
        sink: &EventSink,
    ) -> Result<()> {
        let start = Instant::now();
        let dir = self.root.join("lean/RIFTGoal");
        fs::create_dir_all(&dir)?;
        let name = format!("G{}", goal.goal_id);
        let src = dir.join(format!("{name}.lean"));
        // Publish each file only after it is complete and read-only. Lean may
        // leave a partial object on failure or when the goal is withdrawn.
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(source(goal).as_bytes())?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o444))?;
        file.persist(&src)?;
        sink.event(Event::ProofGoalPublished {
            goal_id: goal.goal_id,
            source_ms: elapsed(start),
        })
        .await?;

        let staging = tempfile::tempdir_in(&dir)?;
        let output = staging.path().join(format!("{name}.olean"));
        let mut cmd = self.lean();
        cmd.arg("-o").arg(&output).arg(&src);
        let (status, out, err) = capture_with(cmd, Duration::from_secs(120), |cmd| {
            resources.spawn(cmd, Role::Adaptive)
        })
        .await?;
        ensure!(status.success(), "goal compilation: {out}{err}");
        fs::set_permissions(&output, fs::Permissions::from_mode(0o444))?;
        fs::rename(output, src.with_extension("olean"))?;
        Ok(())
    }

    // Serialise short kernel requests only. Cancellation drops a checked-out
    // worker, so an old reply can never be consumed by the next request.
    async fn kernel(&self, request: serde_json::Value, resources: &Resources) -> Result<String> {
        let mut worker = self.worker.lock().await;
        let mut server = match worker.take() {
            Some(server) => server,
            None => self.preload(resources).await?,
        };
        let mut request = serde_json::to_vec(&request)?;
        request.push(b'\n');
        let input = server
            .process
            .child
            .stdin
            .as_mut()
            .context("Replay stdin")?;
        input.write_all(&request).await?;
        input.flush().await?;
        let mut line = String::new();
        ensure!(
            server.output.read_line(&mut line).await? > 0,
            "Replay process exited"
        );
        *worker = Some(server);
        Ok(line)
    }

    async fn check(
        &self,
        goal: &ProofGoal,
        artifact: PathBuf,
        resources: &Resources,
    ) -> Result<ReplayOutcome> {
        let (dir, modules) = tokio::task::spawn_blocking(move || {
            let dir = tempfile::tempdir()?;
            let names = archive::unpack(&artifact, dir.path())?;
            Ok::<_, anyhow::Error>((dir, names))
        })
        .await??;
        let line = self
            .kernel(
                serde_json::json!({
                    "goal":goal.module,"directory":dir.path(),"modules":modules,
                    "directInput":crate::design::fixed_base(),
                    "solverOnlyLean":crate::design::solver_only_lean()
                }),
                resources,
            )
            .await?;
        let mut outcome: ReplayOutcome =
            serde_json::from_str(&line).context("invalid kernel response")?;
        if let Some(error) = &mut outcome.error {
            *error = error.chars().take(2000).collect();
        } else {
            ensure!(
                outcome.declarations > 0 && outcome.dependencies == modules,
                "incomplete kernel response"
            );
            outcome.native_axiom_count = outcome.native_axioms.len();
            outcome.base_model_hash = Some(binding::model_hash(dir.path(), &line, &modules).await?);
            self.discharge(&line, dir.path(), &mut outcome).await?;
            if crate::design::orchestration() {
                ensure!(
                    outcome.native_axiom_count == 0,
                    "orchestration disallows custom native computation"
                );
                let supported = outcome.solver_dependencies.iter().any(|d| {
                    if d.kind != goal.kind {
                        return false;
                    }
                    match (&goal.target, &d.normalized_bound) {
                        (None, _) => true,
                        (Some(target), Some(bound)) => {
                            use num_rational::BigRational;
                            matches!((bound.parse::<BigRational>(),target.parse::<BigRational>()),
                                    (Ok(b),Ok(t)) if b>=t)
                        }
                        _ => false,
                    }
                });
                ensure!(
                    supported,
                    "orchestration requires a managed original-model result directly supporting the goal"
                );
            }
        }
        Ok(outcome)
    }

    async fn replay(
        &self,
        goal: &ProofGoal,
        snapshot: ArtifactId,
        artifacts: &ArtifactStore,
        resources: &Resources,
    ) -> ReplayOutcome {
        let start = Instant::now();
        let path = artifacts.path(ArtifactKind::Proof, snapshot);
        let result =
            tokio::time::timeout(Duration::from_secs(180), self.check(goal, path, resources)).await;
        let mut outcome = match result {
            Ok(Ok(outcome)) => outcome,
            failed => {
                let error = match failed {
                    Err(_) => "replay_timeout: exceeded 180 seconds".into(),
                    Ok(Err(e)) => format!("replay_error: {e:#}").chars().take(2000).collect(),
                    _ => unreachable!(),
                };
                ReplayOutcome {
                    error: Some(error),
                    ..Default::default()
                }
            }
        };
        outcome.total_ms = elapsed(start);
        outcome
    }

    // Source publication and compilation do not depend on the resident
    // kernel being warm. Both workers stop with the session.
    pub(crate) async fn serve(
        self,
        jobs: tokio::sync::mpsc::Receiver<solver::Job>,
        idle: tokio::sync::mpsc::UnboundedReceiver<u64>,
        view: watch::Receiver<SolveSnapshot>,
        sink: EventSink,
        artifacts: &ArtifactStore,
        resources: &Arc<Resources>,
    ) {
        tokio::select! {
            _ = self.clone().run_solvers(jobs, resources.clone(), idle, &sink) => {}
            _ = self.goals(view.clone(), &sink, resources) => {}
            _ = self.submissions(view, &sink, artifacts, resources) => {}
        }
    }

    async fn goals(
        &self,
        mut view: watch::Receiver<SolveSnapshot>,
        sink: &EventSink,
        resources: &Resources,
    ) {
        let mut dispatched = None;
        loop {
            let goal = {
                let state = view.borrow_and_update();
                if state.phase != SessionPhase::Running {
                    return;
                }
                state.proof.goal.clone().filter(|g| {
                    state.proof.status == ProofStatus::Preparing && dispatched != Some(g.goal_id)
                })
            };
            if let Some(goal) = goal {
                let goal_id = goal.goal_id;
                dispatched = Some(goal_id);
                let start = Instant::now();
                let result = tokio::select! {
                    biased;
                    _ = view.wait_for(|s| s.phase != SessionPhase::Running || s.proof.id() != Some(goal_id)) => continue,
                    result = self.prepare_goal(&goal, resources, sink) => result,
                };
                let event = match result {
                    Ok(()) => Event::ProofGoalReady {
                        goal_id,
                        goal_ms: elapsed(start),
                    },
                    Err(e) => Event::ProofGoalFailed {
                        goal_id,
                        error: format!("goal_error: {e:#}").chars().take(2000).collect(),
                    },
                };
                if sink.event(event).await.is_err() {
                    return;
                }
            }
            if view.changed().await.is_err() {
                return;
            }
        }
    }

    async fn submissions(
        &self,
        mut view: watch::Receiver<SolveSnapshot>,
        sink: &EventSink,
        artifacts: &ArtifactStore,
        resources: &Resources,
    ) {
        let start = Instant::now();
        let mut worker = self.worker.lock().await;
        *worker = match self.preload(resources).await {
            Ok(server) => {
                if sink
                    .event(Event::ReplayPreloaded {
                        preload_ms: elapsed(start),
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                Some(server)
            }
            Err(e) => {
                eprintln!("Replay preload: {e:#}");
                None
            }
        };
        drop(worker);
        let mut dispatched = None;
        loop {
            let (proof, revision) = {
                let s = view.borrow_and_update();
                if s.phase != SessionPhase::Running {
                    return;
                }
                (s.proof.clone(), s.binding.as_ref().map(|b| b.revision))
            };
            if let (Some(goal), Some(snapshot)) = (&proof.goal, proof.snapshot)
                && proof.status == ProofStatus::Replaying
                && dispatched != Some(proof.attempts)
            {
                dispatched = Some(proof.attempts);
                let goal_id = goal.goal_id;
                let mut outcome = tokio::select! {
                    biased;
                    _ = view.wait_for(|s| s.phase != SessionPhase::Running || s.proof.id() != Some(goal_id)
                        || s.proof.status != ProofStatus::Replaying || s.proof.attempts != proof.attempts) => {
                        continue;
                    }
                    outcome = self.replay(goal, snapshot, artifacts, resources) => outcome,
                };
                outcome.binding_revision = revision;
                if sink
                    .event(Event::ReplayCompleted {
                        goal_id,
                        attempt: proof.attempts,
                        snapshot,
                        outcome,
                    })
                    .await
                    .is_err()
                {
                    return;
                }
            }
            if view.changed().await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goal_source_has_a_closed_exact_proposition() {
        let mut goal = ProofGoal {
            goal_id: 3,
            module: "RIFTGoal.G3".into(),
            theorem: "solution".into(),
            kind: GoalKind::LowerBound,
            target: Some("9999/100".into()),
            dual: None,
        };
        assert!(source(&goal).ends_with("RIFT.IsLowerBound P (9999 / 100 : ℝ)\n"));
        goal.target = Some("-5/2".into());
        assert!(source(&goal).ends_with("RIFT.IsLowerBound P (-(5 / 2) : ℝ)\n"));
        goal.target = None;
        goal.kind = GoalKind::Unbounded;
        assert!(source(&goal).ends_with("RIFT.IsUnboundedBelow P\n"));
        goal.kind = GoalKind::Infeasible;
        assert!(source(&goal).ends_with("RIFT.IsInfeasible P\n"));
    }
}
