use crate::{cli::Format, session::Manifest};
use anyhow::{Context, Result, ensure};
use rift_core::{
    SCHEMA_VERSION,
    controller::{Controller, Effect},
    event::{Event, EventEnvelope},
    result::SolveResult,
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

pub struct Journal {
    sender: mpsc::Sender<Entry>,
    task: JoinHandle<Result<()>>,
}

impl Journal {
    pub fn start(path: PathBuf, format: Format) -> Self {
        let (sender, mut receiver) = mpsc::channel::<Entry>(64);
        let task = tokio::task::spawn_blocking(move || {
            let mut file = BufWriter::new(File::create(&path)?);
            let mut output = (format == Format::Jsonl).then(|| BufWriter::new(io::stdout()));
            while let Some(entry) = receiver.blocking_recv() {
                serde_json::to_writer(&mut file, &entry)?;
                file.write_all(b"\n")?;
                // Expose complete records to readers during a running session.
                file.flush()?;
                if let Some(stdout) = &mut output
                    && !matches!(entry.envelope.event, Event::FinalizationCompleted)
                {
                    let result = (|| -> io::Result<()> {
                        serde_json::to_writer(&mut *stdout, &entry)?;
                        stdout.write_all(b"\n")?;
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
        Self { sender, task }
    }

    pub async fn append(&self, envelope: EventEnvelope, effects: &[Effect]) -> Result<()> {
        self.sender
            .send(Entry {
                envelope,
                effects: audit_effects(effects),
            })
            .await
            .context("session journal stopped accepting events")
    }

    pub async fn finish(self) -> Result<()> {
        drop(self.sender);
        self.task.await?.context("persist session journal")
    }
}

fn audit_effects(effects: &[Effect]) -> Vec<Effect> {
    effects
        .iter()
        .filter(|effect| !matches!(effect, Effect::PublishSnapshot))
        .cloned()
        .collect()
}

pub fn replay(root: &Path) -> Result<SolveResult> {
    let manifest: Manifest =
        serde_json::from_reader(BufReader::new(File::open(root.join("manifest.json"))?))?;
    ensure!(
        manifest.schema_version == SCHEMA_VERSION,
        "unsupported manifest schema"
    );
    let mut controller = Controller::new(manifest.session_id, manifest.controller)?;
    let file = BufReader::new(File::open(root.join("events.jsonl"))?);
    for (index, line) in file.lines().enumerate() {
        let entry: Entry = serde_json::from_str(&line?)
            .with_context(|| format!("invalid journal line {}", index + 1))?;
        let effects = controller.apply(entry.envelope)?;
        ensure!(
            audit_effects(&effects) == entry.effects,
            "journal effects diverge at line {}",
            index + 1
        );
    }
    ensure!(
        controller.snapshot().phase == rift_core::state::SessionPhase::Finished,
        "journal is incomplete"
    );
    let mut result = controller
        .result()
        .context("journal has no committed result")?;
    result.baseline.backend = Some(manifest.baseline.name);
    Ok(result)
}
