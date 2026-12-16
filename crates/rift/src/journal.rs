use crate::cli::Format;
use anyhow::{Context, Result};
use rift_core::{
    ClaimId, EventId, SessionId,
    bounds::Finite,
    claim::{Claim, ClaimDisposition, TrustLevel},
    controller::{Controller, Effect},
    event::{Event, EventEnvelope, Lane},
    result::SolveResult,
};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::PathBuf,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

#[derive(Serialize)]
struct Entry {
    #[serde(flatten)]
    envelope: EventEnvelope,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    effects: Vec<Effect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<rift_core::state::EffectiveBounds>,
}

#[derive(Serialize)]
struct Acceptance {
    #[serde(rename = "type")]
    kind: &'static str,
    event_id: EventId,
    session_id: SessionId,
    elapsed_ms: u64,
    claim_id: ClaimId,
    lane: Lane,
    trust: TrustLevel,
    value: Finite,
    effective: bool,
}

type Progress = (Entry, Vec<Acceptance>);

pub struct Journal {
    sender: mpsc::Sender<(Progress, Option<oneshot::Sender<()>>)>,
    task: JoinHandle<Result<bool>>,
    output: Option<JsonlOutput>,
}

impl Journal {
    pub fn start(path: PathBuf, format: Format) -> Result<Self> {
        let output = (format == Format::Jsonl)
            .then(JsonlOutput::start)
            .transpose()?;
        let mut live = output.as_ref().map(|output| output.sender.clone());
        let (sender, mut receiver) = mpsc::channel::<(Progress, Option<oneshot::Sender<()>>)>(64);
        let task = tokio::task::spawn_blocking(move || {
            let mut file = BufWriter::new(File::create(&path)?);
            let mut skipped_updates = false;
            while let Some(((entry, accepted), ack)) = receiver.blocking_recv() {
                write_line(&mut file, &entry)?;
                // Expose complete records to readers during a running session.
                file.flush()?;
                if let Some(ack) = ack {
                    file.get_ref().sync_data()?;
                    let _ = ack.send(());
                }
                if let Some(sender) = &live
                    && !matches!(entry.envelope.event, Event::FinalizationCompleted)
                    && let Err(error) =
                        sender.try_send(Publication::Progress(Box::new((entry, accepted))))
                {
                    skipped_updates = matches!(error, mpsc::error::TrySendError::Full(_));
                    live = None;
                }
            }
            file.flush()?;
            file.get_ref().sync_all()?;
            Ok(skipped_updates)
        });
        Ok(Self {
            sender,
            task,
            output,
        })
    }

    pub async fn append(
        &self,
        envelope: EventEnvelope,
        effects: &[Effect],
        controller: &Controller,
    ) -> Result<()> {
        let accepted = if self.output.is_some() {
            acceptances(&envelope, effects, controller)
        } else {
            Vec::new()
        };
        let (tx, rx) = oneshot::channel();
        let durable = matches!(
            envelope.event,
            Event::AdaptiveFinished { .. }
                | Event::BoundReported { .. }
                | Event::ClaimReceived {
                    lane: Lane::Adaptive,
                    ..
                }
                | Event::ProofChecked { .. }
                | Event::ProofSubmitted { .. }
                | Event::ProofOffered { .. }
                | Event::MethodReceived { .. }
                | Event::CommitDecision
        );
        let progress = (matches!(
            envelope.event,
            Event::ClaimReceived { .. }
                | Event::BoundReported { .. }
                | Event::SolutionVerified { .. }
                | Event::ProofChecked { .. }
                | Event::CommitDecision
        ) || effects
            .iter()
            .any(|e| matches!(e, Effect::ProofGoalIssued { .. })))
        .then_some(controller.snapshot().effective);
        self.sender
            .send((
                (
                    Entry {
                        progress,
                        envelope,
                        effects: audit_effects(effects),
                    },
                    accepted,
                ),
                durable.then_some(tx),
            ))
            .await
            .context("session journal stopped accepting events")?;
        if durable {
            rx.await.context("persist event")?;
        }
        Ok(())
    }

    pub async fn finish(mut self) -> Result<Option<JsonlOutput>> {
        drop(self.sender);
        let skipped_updates = self.task.await?.context("persist session journal")?;
        if let Some(output) = &mut self.output {
            output.skipped_updates = skipped_updates;
        }
        Ok(self.output)
    }
}

enum Publication {
    Progress(Box<Progress>),
    Finished(Box<SolveResult>),
}

pub struct JsonlOutput {
    sender: mpsc::Sender<Publication>,
    done: oneshot::Receiver<io::Result<()>>,
    skipped_updates: bool,
}

impl JsonlOutput {
    fn start() -> Result<Self> {
        let (sender, receiver) = mpsc::channel(256);
        let (complete, done) = oneshot::channel();
        // A consumer may never read again. A dedicated thread keeps a blocked
        // pipe outside the solver, the journal, and Tokio's shutdown waits.
        std::thread::Builder::new()
            .name("rift-jsonl".into())
            .spawn(move || {
                let _ = complete.send(publish(receiver));
            })?;
        Ok(Self {
            sender,
            done,
            skipped_updates: false,
        })
    }

    pub async fn finish(self, result: &SolveResult) {
        let Self {
            sender,
            done,
            skipped_updates,
        } = self;
        let published = tokio::time::timeout(Duration::from_secs(1), async {
            let _ = sender
                .send(Publication::Finished(Box::new(result.clone())))
                .await;
            drop(sender);
            done.await
        })
        .await;
        match published {
            Ok(Ok(Ok(()))) if !skipped_updates => {}
            Ok(Ok(Err(error))) if error.kind() == io::ErrorKind::BrokenPipe => {}
            Ok(Ok(Err(error))) => {
                let _ = writeln!(
                    io::stderr(),
                    "JSONL output stopped ({error}). The journal and result are saved."
                );
            }
            _ => {
                let _ = writeln!(
                    io::stderr(),
                    "JSONL output was truncated. The journal and result are saved."
                );
            }
        }
    }
}

fn publish(mut receiver: mpsc::Receiver<Publication>) -> io::Result<()> {
    let mut stdout = BufWriter::new(File::from(rustix::io::dup(io::stdout())?));
    while let Some(publication) = receiver.blocking_recv() {
        match publication {
            Publication::Progress(progress) => {
                let (entry, accepted) = *progress;
                write_line(&mut stdout, &entry)?;
                for report in accepted {
                    write_line(&mut stdout, &report)?;
                }
            }
            Publication::Finished(result) => {
                write_line(
                    &mut stdout,
                    &serde_json::json!({
                        "type": "session_finished",
                        "elapsed_ms": result.termination.elapsed_ms,
                        "status": result.status,
                        "result": result,
                    }),
                )?;
            }
        }
        stdout.flush()?;
    }
    Ok(())
}

fn write_line(writer: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *writer, value)?;
    writer.write_all(b"\n")
}

fn acceptances(
    envelope: &EventEnvelope,
    effects: &[Effect],
    controller: &Controller,
) -> Vec<Acceptance> {
    let global = controller.snapshot().effective;
    effects
        .iter()
        .filter_map(|effect| {
            let Effect::ClaimChanged {
                claim_id,
                disposition: ClaimDisposition::Accepted,
                ..
            } = effect
            else {
                return None;
            };
            let record = controller.claim(*claim_id)?;
            if record.disposition != ClaimDisposition::Accepted {
                return None;
            }
            let (kind, value, effective) = match record.claim {
                Claim::PrimalSolution { .. } => (
                    "primal_accepted",
                    record.verified?.quality.objective,
                    global
                        .primal
                        .is_some_and(|entry| entry.bound.claim_id == *claim_id),
                ),
                Claim::DualBound { value, .. } | Claim::Optimal { bound: value, .. } => (
                    "dual_accepted",
                    value,
                    global.dual.is_some_and(|entry| entry.claim_id == *claim_id),
                ),
                _ => return None,
            };
            Some(Acceptance {
                kind,
                event_id: envelope.id,
                session_id: envelope.session_id,
                elapsed_ms: envelope.elapsed_ms,
                claim_id: *claim_id,
                lane: record.source,
                trust: record.trust,
                value,
                effective,
            })
        })
        .collect()
}

fn audit_effects(effects: &[Effect]) -> Vec<Effect> {
    effects
        .iter()
        .filter(|effect| !matches!(effect, Effect::PublishSnapshot))
        .cloned()
        .collect()
}
