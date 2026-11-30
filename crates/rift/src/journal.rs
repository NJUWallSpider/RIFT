use crate::{cli::Format, session::Manifest};
use anyhow::{Context, Result, ensure};
use rift_core::{
    ClaimId, EventId, SCHEMA_VERSION, SessionId,
    bounds::Finite,
    claim::{Claim, ClaimDisposition, TrustLevel},
    controller::{Controller, Effect},
    event::{Event, EventEnvelope, Lane},
    result::SolveResult,
    state::{SessionPhase, SolveSnapshot},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};
use tokio::{sync::mpsc, task::JoinHandle};

#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    envelope: EventEnvelope,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    effects: Vec<Effect>,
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

pub struct Journal {
    sender: mpsc::Sender<(Entry, Vec<Acceptance>)>,
    task: JoinHandle<Result<()>>,
    jsonl: bool,
}

impl Journal {
    pub fn start(path: PathBuf, format: Format) -> Self {
        let jsonl = format == Format::Jsonl;
        let (sender, mut receiver) = mpsc::channel::<(Entry, Vec<Acceptance>)>(64);
        let task = tokio::task::spawn_blocking(move || {
            let mut file = BufWriter::new(File::create(&path)?);
            let mut output = jsonl.then(|| BufWriter::new(io::stdout()));
            while let Some((entry, accepted)) = receiver.blocking_recv() {
                write_line(&mut file, &entry)?;
                // Expose complete records to readers during a running session.
                file.flush()?;
                if let Some(stdout) = &mut output
                    && !matches!(entry.envelope.event, Event::FinalizationCompleted)
                {
                    let result = (|| -> io::Result<()> {
                        write_line(stdout, &entry)?;
                        for report in accepted {
                            write_line(stdout, &report)?;
                        }
                        stdout.flush()
                    })();
                    if let Err(error) = result {
                        if error.kind() != io::ErrorKind::BrokenPipe {
                            eprintln!("JSONL output stopped: {error}");
                        }
                        output = None;
                    }
                }
            }
            file.flush()?;
            file.get_ref().sync_all()?;
            Ok(())
        });
        Self {
            sender,
            task,
            jsonl,
        }
    }

    pub async fn append(
        &self,
        envelope: EventEnvelope,
        effects: &[Effect],
        controller: &Controller,
    ) -> Result<()> {
        let accepted = if self.jsonl {
            acceptances(&envelope, effects, controller)
        } else {
            Vec::new()
        };
        self.sender
            .send((
                Entry {
                    envelope,
                    effects: audit_effects(effects),
                },
                accepted,
            ))
            .await
            .context("session journal stopped accepting events")
    }

    pub async fn finish(self) -> Result<()> {
        drop(self.sender);
        self.task.await?.context("persist session journal")
    }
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

pub struct Replayed {
    pub manifest: Manifest,
    pub result: SolveResult,
}

pub fn replay(root: &Path, mut visit: impl FnMut(&SolveSnapshot, &str)) -> Result<Replayed> {
    let manifest: Manifest =
        serde_json::from_reader(BufReader::new(File::open(root.join("manifest.json"))?))?;
    ensure!(
        manifest.schema_version == SCHEMA_VERSION,
        "unsupported manifest schema"
    );
    let mut controller = Controller::new(manifest.session_id, manifest.controller.clone())?;
    let file = BufReader::new(File::open(root.join("events.jsonl"))?);
    for (index, line) in file.lines().enumerate() {
        let line = line?;
        let entry: Entry = serde_json::from_str(&line)
            .with_context(|| format!("invalid journal line {}", index + 1))?;
        let effects = controller
            .apply(entry.envelope)
            .with_context(|| format!("invalid journal event at line {}", index + 1))?;
        ensure!(
            audit_effects(&effects) == entry.effects,
            "journal effects diverge at line {}",
            index + 1
        );
        visit(controller.snapshot(), &line);
    }
    ensure!(
        controller.snapshot().phase == SessionPhase::Finished,
        "journal is incomplete"
    );
    let mut result = controller
        .result()
        .context("journal has no committed result")?;
    result.baseline.backend = Some(manifest.baseline.name.clone());
    Ok(Replayed { manifest, result })
}
