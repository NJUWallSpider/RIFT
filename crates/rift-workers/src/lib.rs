//! Native APIs live in their own process and submit candidates to RIFT over stdout.

#[cfg(feature = "copt")]
pub mod copt;
#[cfg(all(
    test,
    any(
        feature = "highs",
        feature = "scip",
        feature = "gurobi",
        feature = "copt"
    )
))]
mod differential;
#[cfg(feature = "gurobi")]
pub mod gurobi;
#[cfg(feature = "highs")]
pub mod highs;
#[cfg(feature = "scip")]
pub mod scip;

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Parser;
use libloading::Library;
use rift_core::{
    bounds::Finite,
    model::{Model, ObjectiveSense, VariableKind},
    mps,
    protocol::{MAX_CONTROL_FRAME, PROTOCOL_VERSION, WorkerMessage, WorkerStatus},
    solution::Solution,
    verifier::{Tolerances, VerificationError, verify},
};
use signal_hook::consts::{SIGINT, SIGTERM};
use std::{
    env,
    ffi::{CStr, OsStr, c_char, c_void},
    fs::File,
    io::{self, BufReader, BufWriter, Write},
    os::unix::ffi::OsStrExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

pub trait NativeBackend: Sized {
    const NAME: &'static str;

    fn open() -> Result<Self>;
    fn version(&self) -> Result<String>;
    fn solver_symbol(&self) -> *const c_void;
    fn probe(&self) -> Result<()> {
        Ok(())
    }
    fn solve(&mut self, model: &Model, options: &Options, output: &Output) -> Result<Outcome>;
}

#[derive(Parser)]
struct Args {
    #[arg(long)]
    probe: bool,
    #[arg(long, required_unless_present = "probe")]
    model: Option<PathBuf>,
    #[arg(long)]
    expected_library_hash: Option<blake3::Hash>,
    #[arg(long, default_value_t = 3600.0)]
    time_limit: f64,
    #[arg(long, default_value_t = 1)]
    threads: i32,
    #[arg(long, default_value = "stdout", value_parser = ["stdout"])]
    event_channel: String,
}

pub struct Options {
    started: Instant,
    deadline: Instant,
    pub threads: i32,
}

impl Options {
    pub fn seconds_remaining(&self) -> f64 {
        self.deadline
            .saturating_duration_since(Instant::now())
            .as_secs_f64()
    }
}

pub struct Outcome {
    pub status: WorkerStatus,
    pub native_status: String,
    pub bound: Option<Finite>,
    pub solution: Option<Vec<f64>>,
}

pub fn main<B: NativeBackend>() {
    if let Err(error) = entry::<B>() {
        eprintln!("rift-worker-{}: {error:#}", B::NAME);
        std::process::exit(1);
    }
}

fn entry<B: NativeBackend>() -> Result<()> {
    let args = Args::parse();
    let start = Instant::now();
    let limit =
        Duration::try_from_secs_f64(args.time_limit).context("invalid worker time limit")?;
    ensure!(args.threads > 0, "worker thread count must be positive");
    let deadline = start
        .checked_add(limit)
        .context("worker time limit overflow")?;
    let options = Options {
        started: start,
        deadline,
        threads: args.threads,
    };

    // Keep the binary protocol on its original descriptor. Native libraries
    // are free to use stdout or stderr for their own diagnostics.
    let channel = File::from(rustix::io::dup(io::stdout())?);
    rustix::stdio::dup2_stdout(io::stderr())?;
    let mut backend = B::open()?;
    let version = backend.version()?;
    if args.probe {
        let library_hash = library_hash(backend.solver_symbol())?;
        backend.probe()?;
        let mut channel = channel;
        serde_json::to_writer(
            &mut channel,
            &serde_json::json!({
                "protocol_version": PROTOCOL_VERSION,
                "backend": B::NAME,
                "version": version,
                "library_hash": library_hash.to_hex().as_str(),
            }),
        )?;
        return Ok(());
    }
    if let Some(expected) = args.expected_library_hash {
        ensure!(
            library_hash(backend.solver_symbol())? == expected,
            "native solver library hash differs from the worker probe"
        );
    }
    let path = args.model.context("provide an MPS file")?;
    let stop = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(SIGINT, Arc::clone(&stop))?;
    signal_hook::flag::register(SIGTERM, Arc::clone(&stop))?;
    let model = mps::parse_until(BufReader::new(File::open(path)?), || {
        stop.load(Ordering::Relaxed) || options.seconds_remaining() == 0.0
    })?;
    let (send, receive) = mpsc::sync_channel(8);
    let progress = Arc::new(Mutex::new(Progress::default()));
    let writer = {
        let progress = Arc::clone(&progress);
        std::thread::spawn(move || write_events(channel, version, receive, progress))
    };
    let output = Output {
        send,
        progress,
        stop,
        sense: model.sense,
    };
    output.log(&format!(
        "{} loaded {} columns, {} rows and {} nonzeros\n",
        B::NAME,
        model.columns.len(),
        model.rows.len(),
        model.matrix.values.len()
    ));
    let result = if model.columns.is_empty() {
        solve_empty(&model)
    } else {
        backend.solve(&model, &options, &output)
    };
    let result = result.and_then(|mut outcome| {
        output.log(&format!(
            "{}: {} after {:.3}s\n",
            B::NAME,
            outcome.native_status,
            options.started.elapsed().as_secs_f64()
        ));
        if let Some(solution) = outcome.solution.take() {
            output
                .send
                .send(Message::Incumbent(solution))
                .context("send final incumbent")?;
        }
        output
            .send
            .send(Message::Frame(WorkerMessage::Finished {
                status: outcome.status,
                native_status: outcome.native_status,
                bound: outcome.bound,
            }))
            .context("send native terminal state")
    });
    drop(output);
    writer
        .join()
        .map_err(|_| anyhow!("native event writer panicked"))??;
    result
}

fn library_hash(symbol: *const c_void) -> Result<blake3::Hash> {
    // The backend still holds the SDK open while dladdr identifies the image
    // containing the actual solve entry point, including when loaded by soname.
    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
    ensure!(
        unsafe { libc::dladdr(symbol, info.as_mut_ptr()) } != 0,
        "locate loaded native solver library"
    );
    let info = unsafe { info.assume_init() };
    ensure!(
        !info.dli_fname.is_null(),
        "native solver library has no path"
    );
    let path = unsafe { CStr::from_ptr(info.dli_fname) };
    let file =
        File::open(OsStr::from_bytes(path.to_bytes())).context("open native solver library")?;
    Ok(blake3::Hasher::new()
        .update_reader(file)
        .context("hash native solver library")?
        .finalize())
}

fn solve_empty(model: &Model) -> Result<Outcome> {
    // Feasibility of an empty vector depends only on the exact signs of the row limits.
    if model
        .rows
        .iter()
        .any(|row| row.lower > 0.0 || row.upper < 0.0)
    {
        return Ok(Outcome {
            status: WorkerStatus::Infeasible,
            native_status: "empty_model_infeasible".into(),
            bound: None,
            solution: None,
        });
    }
    let checked = verify(model, Solution::dense(Vec::new()), Tolerances::default())
        .map_err(|err: VerificationError| anyhow!(err))?;
    Ok(Outcome {
        status: WorkerStatus::Optimal,
        native_status: "empty_model_optimal".into(),
        bound: Some(checked.quality.objective),
        solution: Some(checked.values),
    })
}

enum Message {
    Frame(WorkerMessage),
    Incumbent(Vec<f64>),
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
}

impl Output {
    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn incumbent(&self, values: Vec<f64>) {
        if self.send.send(Message::Incumbent(values)).is_err() {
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
            Message::Incumbent(values) => {
                let data = serde_json::to_vec(&Solution::dense(values))?;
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

pub(crate) fn callback<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

pub(crate) fn finite(value: f64, infinity: f64) -> Option<Finite> {
    (value.abs() < infinity)
        .then(|| Finite::try_from(value).ok())
        .flatten()
}

pub(crate) fn is_mip(model: &Model) -> bool {
    model
        .columns
        .iter()
        .any(|column| column.kind == VariableKind::Integer)
}

pub(crate) fn native_sense(sense: ObjectiveSense) -> i32 {
    match sense {
        ObjectiveSense::Minimize => 1,
        ObjectiveSense::Maximize => -1,
    }
}

pub(crate) fn bound_value(value: f64, infinity: f64) -> Result<f64> {
    if value.is_infinite() {
        Ok(infinity.copysign(value))
    } else if value.is_finite() && value.abs() < infinity {
        Ok(value)
    } else {
        bail!("finite MPS bound {value} exceeds the native solver's supported range")
    }
}

pub(crate) fn lp_bound(
    model: &Model,
    reduced_cost: &[f64],
    row_dual: &[f64],
    infinity: f64,
) -> Option<Finite> {
    let mut sum = model.objective_offset;
    let mut correction = 0.0;
    let terms = model
        .columns
        .iter()
        .zip(reduced_cost)
        .map(|(col, &dual)| (col.lower, col.upper, dual))
        .chain(
            model
                .rows
                .iter()
                .zip(row_dual)
                .map(|(row, &dual)| (row.lower, row.upper, dual)),
        );
    for (lower, upper, dual) in terms {
        if dual == 0.0 {
            continue;
        }
        let rhs = if model.sense.normalize(dual) > 0.0 {
            lower
        } else {
            upper
        };
        if !rhs.is_finite() {
            return None;
        }
        let term = rhs * dual;
        let next = sum + term;
        correction += if sum.abs() >= term.abs() {
            (sum - next) + term
        } else {
            (term - next) + sum
        };
        sum = next;
    }
    finite(sum + correction, infinity)
}

pub(crate) fn c_string(pointer: *const c_char) -> Option<String> {
    // Callers obtain a valid string or null from the vendor callback or API.
    if pointer.is_null() {
        None
    } else {
        Some(
            unsafe { CStr::from_ptr(pointer) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

pub(crate) fn library(
    explicit: &str,
    stem: &str,
    vendor_home: &[&str],
    additional: impl IntoIterator<Item = PathBuf>,
) -> Result<Library> {
    // SDKs are trusted, user-installed native code executing only in this worker.
    if let Some(value) = env::var_os(explicit) {
        let path = PathBuf::from(value);
        ensure!(
            path.is_absolute(),
            "{explicit} must be an absolute library path"
        );
        return unsafe { Library::new(&path) }.with_context(|| format!("load {}", path.display()));
    }
    let filename = if cfg!(target_os = "macos") {
        format!("{stem}.dylib")
    } else {
        format!("{stem}.so")
    };
    let home = env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/lib"));
    let bundled = env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|dir| dir.join("../lib")));
    let installs = vendor_home
        .iter()
        .filter_map(|key| env::var_os(key).map(|root| PathBuf::from(root).join("lib")));
    for dir in bundled
        .into_iter()
        .chain(installs)
        .chain(home)
        .chain([
            PathBuf::from("/opt/homebrew/lib"),
            PathBuf::from("/usr/local/lib"),
        ])
        .chain(additional)
    {
        let path = dir.join(&filename);
        if path.is_file() {
            return unsafe { Library::new(&path) }
                .with_context(|| format!("load {}", path.display()));
        }
    }
    unsafe { Library::new(Path::new(&filename)) }
        .with_context(|| format!("install {filename} or set {explicit}"))
}

macro_rules! api {
    ($name:ident { $($field:ident: $ty:ty = $symbol:literal),+ $(,)? }) => {
        struct $name { $( $field: $ty ),+ }

        impl $name {
            fn load(library: &libloading::Library) -> anyhow::Result<Self> {
                Ok(Self {
                    // Each field uses the vendor header's exact symbol and C ABI.
                    $( $field: *unsafe { library.get::<$ty>(concat!($symbol, "\0").as_bytes()) }
                        .map_err(|error| anyhow::anyhow!("{}: {error}", $symbol))?, )+
                })
            }
        }
    };
}

pub(crate) use api;
