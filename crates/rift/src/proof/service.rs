use super::{
    Inputs, ProofTask, error_result, hash_file, publish, stopped, target, verifier::LeanVerifier,
    verify_candidate, write_file,
};
use crate::{
    agent::{
        auth::Installation,
        proof::{Attempt, ProofAgent, ProofSandbox},
    },
    artifact::{ArtifactKind, ArtifactStore},
    config::ProofSettings,
    runtime::{EventSink, resources::Resources},
    session::{self, SessionPaths},
};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ArtifactId, SessionId,
    event::Event,
    proof::{ProofBinding, ProofResult, ProofStatus},
};
use std::{
    collections::HashMap, fs::DirBuilder, os::unix::fs::DirBuilderExt, path::PathBuf, sync::Arc,
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinSet, time::Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) struct Service {
    jobs: mpsc::Sender<Job>,
    active: HashMap<Uuid, (ProofBinding, CancellationToken)>,
    cancel: CancellationToken,
}

struct Job {
    binding: ProofBinding,
    evidence: ArtifactId,
    deadline: Instant,
    cancel: CancellationToken,
}

pub(crate) struct Engine {
    settings: ProofSettings,
    verifier: LeanVerifier,
    sandbox: ProofSandbox,
    install: Installation,
    resources: Arc<Resources>,
    inputs: Inputs,
    agent: Option<ProofAgent>,
}

impl Service {
    pub fn start(
        mut engine: Engine,
        artifacts: Arc<ArtifactStore>,
        cancel: CancellationToken,
        sink: EventSink,
        tasks: &mut JoinSet<()>,
    ) -> Self {
        let (jobs, mut queue) = mpsc::channel::<Job>(engine.settings.queue_capacity);
        let stop = cancel.clone();
        tasks.spawn(async move {
            loop {
                let next = tokio::select! {
                    biased;
                    _ = stop.cancelled(), if !queue.is_closed() => {
                        queue.close();
                        continue;
                    }
                    job = queue.recv() => job,
                };
                let Some(job) = next else { break };
                let evidence = artifacts.path(ArtifactKind::Evidence, job.evidence);
                let result = engine
                    .execute(
                        job.binding,
                        (evidence, job.evidence),
                        job.deadline,
                        &job.cancel,
                        Some(&sink),
                    )
                    .await;
                publish(Some(&sink), Event::ProofFinished { result }).await;
            }
            engine.stop().await;
        });
        Self {
            jobs,
            active: HashMap::new(),
            cancel,
        }
    }

    pub fn submit(
        &mut self,
        binding: ProofBinding,
        evidence: ArtifactId,
        start: std::time::Instant,
    ) -> Option<Event> {
        let cancel = self.cancel.child_token();
        let deadline = (start + Duration::from_millis(binding.deadline)).into();
        let job = Job {
            binding,
            evidence,
            deadline,
            cancel: cancel.clone(),
        };
        let detail = match self.jobs.try_send(job) {
            Ok(()) => {
                self.active.insert(binding.task_id, (binding, cancel));
                return None;
            }
            Err(mpsc::error::TrySendError::Full(_)) => "the bounded proof queue is full",
            Err(mpsc::error::TrySendError::Closed(_)) => "the proof worker is unavailable",
        };
        Some(Event::ProofFinished {
            result: ProofResult::new(binding, ProofStatus::Error, Some(detail.into())),
        })
    }

    pub fn cancel(&mut self, task_id: Uuid) {
        if let Some((_, token)) = self.active.remove(&task_id) {
            token.cancel();
        }
    }

    pub fn finished(&mut self, binding: ProofBinding) {
        if self
            .active
            .get(&binding.task_id)
            .is_some_and(|(active, _)| *active == binding)
        {
            self.active.remove(&binding.task_id);
        }
    }
}

impl Engine {
    pub fn for_session(
        settings: ProofSettings,
        verifier: LeanVerifier,
        paths: &SessionPaths,
        install: Installation,
        resources: Arc<Resources>,
    ) -> Result<Self> {
        let transcript = paths.adaptive.join("transcript.jsonl");
        // The App Server client appends to the same file once Adaptive starts.
        std::fs::File::create_new(&transcript)?;
        let inputs = Inputs {
            original_model: paths.model(),
            adaptive_workspace: paths.workspace.clone(),
            adaptive_transcript: transcript,
        };
        Self::new(
            settings,
            verifier,
            paths.root.join("proof"),
            paths.artifacts.join("evidence"),
            install,
            resources,
            inputs,
        )
    }

    pub(super) fn new(
        settings: ProofSettings,
        verifier: LeanVerifier,
        root: PathBuf,
        evidence_root: PathBuf,
        install: Installation,
        resources: Arc<Resources>,
        inputs: Inputs,
    ) -> Result<Self> {
        let sandbox = ProofSandbox {
            root,
            adaptive_workspace: inputs.adaptive_workspace.clone(),
            adaptive_transcript: inputs.adaptive_transcript.clone(),
            evidence_root,
            lean: verifier.lean().to_owned(),
            lean_path: verifier.lean_path().to_vec(),
        };
        sandbox.prepare()?;
        Ok(Self {
            settings,
            verifier,
            sandbox,
            install,
            resources,
            inputs,
            agent: None,
        })
    }

    pub(super) async fn execute(
        &mut self,
        binding: ProofBinding,
        evidence: (PathBuf, ArtifactId),
        deadline: Instant,
        cancel: &CancellationToken,
        sink: Option<&EventSink>,
    ) -> ProofResult {
        let started = Instant::now();
        let directory = self
            .sandbox
            .root
            .join("tasks")
            .join(binding.task_id.to_string());
        let made = DirBuilder::new().mode(0o700).create(&directory);
        if let Err(error) = made {
            return error_result(binding, error.into());
        }
        let archived = self
            .process(binding, evidence, directory.clone(), deadline, cancel, sink)
            .await;
        let mut result = match archived {
            Ok(result) => result,
            Err(error) => {
                stopped(binding, deadline, cancel).unwrap_or_else(|| error_result(binding, error))
            }
        };
        result.task_ms = Some(started.elapsed().as_millis() as u64);
        if let Err(error) = session::write_json(&directory.join("result.json"), &result) {
            result.status = ProofStatus::Error;
            result.detail = Some(format!("archive proof result: {error:#}"));
        }
        result
    }

    async fn process(
        &mut self,
        binding: ProofBinding,
        (evidence, evidence_hash): (PathBuf, ArtifactId),
        directory: PathBuf,
        deadline: Instant,
        cancel: &CancellationToken,
        sink: Option<&EventSink>,
    ) -> Result<ProofResult> {
        let started = Instant::now();
        session::write_json(&directory.join("request.json"), &binding)?;
        if let Some(result) = stopped(binding, deadline, cancel) {
            return Ok(result);
        }
        let storage = directory.clone();
        let inputs = self.inputs.clone();
        let stop = cancel.clone();
        let (task, source, exact) = tokio::task::spawn_blocking(move || {
            let mut interrupted = || stop.is_cancelled() || Instant::now() >= deadline;
            ensure!(
                ArtifactId(hash_file(&evidence, &mut interrupted)?) == evidence_hash,
                "archived evidence hash mismatch"
            );
            let (model, source) = target(binding, &inputs.original_model, interrupted)?;
            let task = ProofTask {
                binding,
                model_path: storage.join("exact-model.json"),
                original_model_path: inputs.original_model,
                target_path: storage.join("RIFTTarget.lean"),
                target_hash: ArtifactId::of(source.as_bytes()),
                archived_evidence_path: evidence,
                evidence_hash,
                adaptive_workspace: inputs.adaptive_workspace,
                adaptive_transcript: inputs.adaptive_transcript,
            };
            write_file(&task.target_path, source.as_bytes())?;
            session::write_json(&task.model_path, &model)?;
            session::write_json(&storage.join("task.json"), &task)?;
            Ok::<_, anyhow::Error>((task, source, model))
        })
        .await??;
        if let Some(result) = stopped(binding, deadline, cancel) {
            return Ok(result);
        }
        if self.agent.is_none() {
            let agent = tokio::time::timeout_at(
                deadline,
                ProofAgent::start(
                    &self.install,
                    &self.resources,
                    self.sandbox.clone(),
                    self.settings.model.as_deref(),
                    &self.settings.effort,
                    self.settings.cpus,
                    cancel,
                ),
            )
            .await
            .context("Proof Agent startup exceeded its deadline")??;
            self.agent = Some(agent);
        }
        publish(
            sink,
            Event::ProofAgentStarted {
                task_id: binding.task_id,
                claim_id: binding.claim_id,
            },
        )
        .await;
        let agent = self.agent.as_mut().expect("Proof Agent started");
        let generation = Instant::now();
        let attempt = agent
            .attempt(
                &task,
                binding.task_id,
                deadline,
                cancel,
                crate::agent::proof::Submission::LeanOrWitness,
            )
            .await;
        let generation_ms = generation.elapsed().as_millis() as u64;
        let mut result = match attempt {
            Ok(Attempt::Candidate(candidate)) => {
                write_file(&directory.join("Candidate.lean"), &candidate)?;
                let proof_hash = ArtifactId::of(&candidate);
                publish(
                    sink,
                    Event::ProofCandidateArchived {
                        task_id: binding.task_id,
                        claim_id: binding.claim_id,
                        proof_hash,
                    },
                )
                .await;
                verify_candidate(&self.verifier, &task, &source, &candidate, deadline, cancel).await
            }
            Ok(Attempt::Witness(bytes)) => {
                write_file(&directory.join("Witness.json"), &bytes)?;
                publish(
                    sink,
                    Event::ProofCandidateArchived {
                        task_id: binding.task_id,
                        claim_id: binding.claim_id,
                        proof_hash: ArtifactId::of(&bytes),
                    },
                )
                .await;
                super::witness::certify(
                    &self.verifier,
                    super::witness::Evidence {
                        task: &task,
                        exact: &exact,
                        source: &source,
                        bytes: &bytes,
                    },
                    false,
                    super::witness::Run {
                        directory: &directory,
                        started,
                        deadline,
                        cancel,
                    },
                )
                .await?
                .result
            }
            Ok(Attempt::Cancelled) => ProofResult::new(
                binding,
                ProofStatus::Cancelled,
                Some("Proof Agent was cancelled".into()),
            ),
            Ok(Attempt::Unknown) => stopped(binding, deadline, cancel).unwrap_or_else(|| {
                ProofResult::new(
                    binding,
                    ProofStatus::Unknown,
                    Some("Proof Agent submitted no candidate".into()),
                )
            }),
            Err(error) => {
                stopped(binding, deadline, cancel).unwrap_or_else(|| error_result(binding, error))
            }
        };
        result.generation_ms = Some(generation_ms);
        result.target_hash = Some(task.target_hash);
        Ok(result)
    }

    pub(super) async fn stop(&mut self) {
        if let Some(agent) = &mut self.agent {
            agent.stop().await;
        }
    }
}

pub(super) fn standalone_resources(id: SessionId, settings: &ProofSettings) -> Arc<Resources> {
    Resources::prepare(id, settings.cpus)
}
