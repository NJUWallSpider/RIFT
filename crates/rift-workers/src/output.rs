use super::Outcome;
use anyhow::{Context, Result, ensure};
use rift_core::{
    bounds::{Finite, ObjectiveSense},
    miplib::Model,
    protocol::{MAX_CONTROL_FRAME, PROTOCOL_VERSION, WorkerMessage},
};
use std::{
    fs::File,
    io::{BufWriter, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

pub struct Candidate {
    objective: Finite,
    values: Vec<f64>,
}

impl Candidate {
    pub(super) fn new(objective: f64, values: Vec<f64>) -> Result<Self> {
        Ok(Self {
            objective: objective.try_into()?,
            values,
        })
    }
}

enum Message {
    Frame(WorkerMessage),
    Incumbent(Candidate),
    Progress,
}

#[derive(Default)]
struct Progress {
    bound: Option<Finite>,
    nodes: Option<u64>,
}

pub struct Output {
    send: SyncSender<Message>,
    progress: Arc<Mutex<Progress>>,
    stop: Arc<AtomicBool>,
    sense: ObjectiveSense,
    #[cfg(feature = "highs")]
    pub(super) names: Arc<[Box<str>]>,
}

impl Output {
    pub(super) fn start(
        channel: File,
        version: String,
        model: &Model,
        stop: Arc<AtomicBool>,
    ) -> (Self, JoinHandle<Result<()>>) {
        let (send, receive) = mpsc::sync_channel(8);
        let progress = Arc::new(Mutex::new(Progress::default()));
        let names: Arc<[Box<str>]> = model
            .columns
            .iter()
            .map(|column| column.sol_name.as_ref().unwrap_or(&column.name).clone())
            .collect();
        let writer = {
            let progress = Arc::clone(&progress);
            let names = Arc::clone(&names);
            thread::spawn(move || write_events(channel, version, receive, progress, &names))
        };
        let output = Self {
            send,
            progress,
            stop,
            sense: model.sense,
            #[cfg(feature = "highs")]
            names,
        };
        (output, writer)
    }

    pub(super) fn finish(&self, outcome: Outcome) -> Result<()> {
        if let Some(solution) = outcome.solution {
            self.send
                .send(Message::Incumbent(solution))
                .context("send final incumbent")?;
        }
        self.send
            .send(Message::Frame(WorkerMessage::Finished {
                status: outcome.status,
                native_status: outcome.native_status,
                bound: outcome.bound,
            }))
            .context("send native terminal state")
    }

    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn incumbent(&self, objective: f64, values: Vec<f64>) {
        if let Ok(solution) = Candidate::new(objective, values)
            && self.send.send(Message::Incumbent(solution)).is_err()
        {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Coalesce progress; an incumbent always has its own reliable frame.
    pub fn progress(&self, bound: Option<Finite>, nodes: Option<u64>) {
        let mut progress = self.progress.lock().expect("native progress mutex");
        if let Some(bound) = bound
            && progress.bound.is_none_or(|old| {
                self.sense.normalize(bound.get()) > self.sense.normalize(old.get())
            })
        {
            progress.bound = Some(bound);
        }
        if let Some(nodes) = nodes {
            progress.nodes = Some(nodes);
        }
        drop(progress);
        let _ = self.send.try_send(Message::Progress);
    }

    pub fn log(&self, text: &str) {
        // Limit the encoded JSON size even when every byte needs escaping.
        let mut offset = 0;
        while offset < text.len() {
            let mut end = (offset + 4096).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            if self
                .send
                .send(Message::Frame(WorkerMessage::Log {
                    text: text[offset..end].into(),
                }))
                .is_err()
            {
                self.stop.store(true, Ordering::Relaxed);
                break;
            }
            offset = end;
        }
    }
}

fn write_events(
    channel: File,
    version: String,
    receive: Receiver<Message>,
    progress: Arc<Mutex<Progress>>,
    names: &[Box<str>],
) -> Result<()> {
    let mut channel = BufWriter::new(channel);
    write_frame(
        &mut channel,
        &WorkerMessage::Version {
            protocol_version: PROTOCOL_VERSION,
            version,
        },
    )?;
    let mut last_bound = None;
    let mut last_nodes = None;
    for message in receive {
        let progress = std::mem::take(&mut *progress.lock().expect("native progress mutex"));
        if let Some(value) = progress.bound
            && last_bound != Some(value)
        {
            write_frame(&mut channel, &WorkerMessage::DualBound { value })?;
            last_bound = Some(value);
        }
        if let Some(nodes) = progress.nodes
            && last_nodes != Some(nodes)
        {
            write_frame(&mut channel, &WorkerMessage::Progress { nodes })?;
            last_nodes = Some(nodes);
        }
        match message {
            Message::Frame(frame) => write_frame(&mut channel, &frame)?,
            Message::Incumbent(solution) => {
                ensure!(
                    solution.values.len() == names.len(),
                    "invalid incumbent length"
                );
                let mut data = Vec::new();
                writeln!(data, "=obj= {:e}", solution.objective.get())?;
                for (name, value) in names.iter().zip(solution.values) {
                    if value != 0.0 {
                        writeln!(data, "{name} {value:e}")?;
                    }
                }
                write_frame(
                    &mut channel,
                    &WorkerMessage::Incumbent {
                        solution_bytes: data.len() as u64,
                    },
                )?;
                channel.write_all(&data)?;
                channel.flush()?;
            }
            Message::Progress => {}
        }
    }
    Ok(())
}

fn write_frame(channel: &mut impl Write, message: &WorkerMessage) -> Result<()> {
    let frame = serde_json::to_vec(message)?;
    ensure!(
        frame.len() <= MAX_CONTROL_FRAME,
        "native control frame exceeds the size limit"
    );
    channel.write_all(&(frame.len() as u32).to_be_bytes())?;
    channel.write_all(&frame)?;
    channel.flush()?;
    Ok(())
}
