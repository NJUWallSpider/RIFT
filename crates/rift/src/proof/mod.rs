//! One resident Lean kernel per solve. No Agent directory enters its search path.
pub(crate) mod archive;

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
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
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

pub(crate) struct Replay {
    prefix: PathBuf,
    root: PathBuf,
    imports: OsString,
    server: Option<Server>,
    preload_ms: u64,
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn source(goal: &ProofGoal) -> String {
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
            format!("RIFT.IsLowerBound P ({value} : ℝ)")
        }
        GoalKind::Infeasible => "RIFT.IsInfeasible P".into(),
        GoalKind::Unbounded => "RIFT.IsUnboundedBelow P".into(),
    };
    format!("import RIFT\ndef RIFT.Goal {{D : Type}} (P : RIFT.Problem D) : Prop := {prop}\n")
}

impl Replay {
    pub(crate) fn new(prefix: &Path, root: PathBuf, imports: &str) -> Result<Self> {
        let imports =
            std::env::join_paths(std::env::split_paths(imports).filter(|p| p.is_absolute()))?;
        Ok(Self {
            prefix: prefix.into(),
            root,
            imports,
            server: None,
            preload_ms: 0,
        })
    }

    fn lean(&self) -> Command {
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

    async fn preload(&mut self, resources: &Resources) -> Result<()> {
        let start = Instant::now();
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
        self.server = Some(Server { process, output });
        self.preload_ms = elapsed(start);
        Ok(())
    }

    async fn prepare_goal(&self, goal: &ProofGoal, resources: &Resources) -> Result<()> {
        let dir = self.root.join("lean/RIFTGoal");
        fs::create_dir_all(&dir)?;
        let name = format!("G{}", goal.goal_id);
        let src = dir.join(format!("{name}.lean"));
        let dest = dir.join(format!("{name}.olean"));
        fs::write(&src, source(goal))?;
        fs::set_permissions(&src, fs::Permissions::from_mode(0o444))?;
        let mut cmd = self.lean();
        cmd.arg("-o").arg(&dest).arg(&src);
        let (status, out, err) = capture_with(cmd, Duration::from_secs(120), |cmd| {
            resources.spawn(cmd, Role::Adaptive)
        })
        .await?;
        ensure!(status.success(), "goal compilation: {out}{err}");
        fs::set_permissions(dest, fs::Permissions::from_mode(0o444))?;
        Ok(())
    }

    async fn check(
        &mut self,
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
        if self.server.is_none() {
            self.preload(resources).await?;
        }
        let mut request = serde_json::to_vec(
            &serde_json::json!({"goal":goal.module,"directory":dir.path(),"modules":modules}),
        )?;
        request.push(b'\n');
        let server = self.server.as_mut().context("missing Replay process")?;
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
        }
        Ok(outcome)
    }

    async fn replay(
        &mut self,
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
                // Discard a process with a potentially unread or out-of-sync reply.
                self.server = None;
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

    pub(crate) async fn serve(
        mut self,
        mut view: watch::Receiver<SolveSnapshot>,
        sink: EventSink,
        artifacts: &ArtifactStore,
        resources: &Resources,
    ) {
        if let Err(e) = self.preload(resources).await {
            eprintln!("Replay preload: {e:#}");
        }
        let mut dispatched = None;
        loop {
            let proof = {
                let s = view.borrow_and_update();
                if s.phase != SessionPhase::Running {
                    return;
                }
                s.proof.clone()
            };
            if let Some(goal) = &proof.goal {
                let key = (goal.goal_id, proof.status, proof.attempts);
                if dispatched != Some(key)
                    && matches!(
                        proof.status,
                        ProofStatus::Preparing | ProofStatus::Replaying
                    )
                {
                    dispatched = Some(key);
                    let id = goal.goal_id;
                    let start = Instant::now();
                    let action = async {
                        if let Some(snapshot) = proof.snapshot {
                            let outcome = self.replay(goal, snapshot, artifacts, resources).await;
                            Event::ReplayCompleted {
                                goal_id: id,
                                attempt: proof.attempts,
                                snapshot,
                                outcome,
                            }
                        } else {
                            match self.prepare_goal(goal, resources).await {
                                Ok(()) => Event::ProofGoalReady {
                                    goal_id: id,
                                    preload_ms: self.preload_ms,
                                    goal_ms: elapsed(start),
                                },
                                Err(e) => Event::ProofGoalFailed {
                                    goal_id: id,
                                    error: format!("goal_error: {e:#}")
                                        .chars()
                                        .take(2000)
                                        .collect(),
                                },
                            }
                        }
                    };
                    let event = tokio::select! {
                        biased;
                        _ = view.wait_for(|s| s.phase != SessionPhase::Running || s.proof.id() != Some(id)) => {
                            // A cancelled request may still write a reply. Never reuse its stream.
                            if proof.snapshot.is_some() {
                                self.server = None;
                            }
                            continue;
                        }
                        event = action => event,
                    };
                    if sink.event(event).await.is_err() {
                        return;
                    }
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
