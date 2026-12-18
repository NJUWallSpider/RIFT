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
mod output;
#[cfg(feature = "scip")]
pub mod scip;

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Parser;
use libloading::Library;
use rift_core::{
    bounds::{Finite, ObjectiveSense},
    dependencies,
    miplib::{self, Model, VariableKind},
    protocol::{PROTOCOL_VERSION, WorkerStatus},
};
use signal_hook::consts::{SIGINT, SIGTERM};
use std::{
    env,
    ffi::{CStr, OsStr, c_char, c_void},
    fs::File,
    io,
    os::unix::ffi::OsStrExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub use output::{Candidate, Output};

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
    #[arg(long, hide = true)]
    probe: bool,
    #[arg(long, requires = "probe", hide = true)]
    library_only: bool,
    #[arg(long, required_unless_present = "probe")]
    model: Option<PathBuf>,
    #[arg(long, hide = true)]
    expected_library_hash: Option<blake3::Hash>,
    #[arg(long, default_value_t = 3600.0)]
    time_limit: f64,
    #[arg(long, default_value_t = 1)]
    threads: i32,
    #[arg(long, default_value = "stdout", value_parser = ["stdout"], hide = true)]
    event_channel: String,
    #[arg(long, hide = true)]
    solution_dir: Option<PathBuf>,
}

pub struct Options {
    started: Instant,
    deadline: Instant,
    pub threads: i32,
    pub solution_dir: Option<PathBuf>,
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
    pub solution: Option<Candidate>,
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
        solution_dir: args.solution_dir,
    };

    // Keep the binary protocol on its original descriptor. Native libraries
    // are free to use stdout or stderr for their own diagnostics.
    let channel = File::from(rustix::io::dup(io::stdout())?);
    rustix::stdio::dup2_stdout(io::stderr())?;
    let mut backend = B::open()?;
    let version = backend.version()?;
    let expected = dependencies::version(B::NAME);
    ensure!(
        version == expected,
        "RIFT requires {} {expected}, but the library reports {version}",
        B::NAME
    );
    if args.probe {
        let library_hash = library_hash(backend.solver_symbol())?;
        if !args.library_only {
            backend.probe()?;
        }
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
    let model = miplib::read_model(&path, || {
        stop.load(Ordering::Relaxed) || options.seconds_remaining() == 0.0
    })?;
    let (output, writer) = Output::start(channel, version, &model, stop);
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
    let result = result.and_then(|outcome| {
        output.log(&format!(
            "{}: {} after {:.3}s\n",
            B::NAME,
            outcome.native_status,
            options.started.elapsed().as_secs_f64()
        ));
        output.finish(outcome)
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

    Ok(Outcome {
        status: WorkerStatus::Optimal,
        native_status: "empty_model_optimal".into(),
        bound: Some(Finite::try_from(model.objective_offset)?),
        solution: Some(Candidate::new(model.objective_offset, Vec::new())?),
    })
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

pub(crate) fn library(backend: &str) -> Result<Library> {
    // SDKs are trusted, user-installed native code executing only in this worker.
    let explicit = dependencies::library_override(backend);
    let path = if let Some(value) = env::var_os(&explicit) {
        let path = PathBuf::from(value);
        ensure!(
            path.is_absolute(),
            "{explicit} must be an absolute library path"
        );
        path
    } else {
        dependencies::library(backend).with_context(|| {
            let version = dependencies::version(backend);
            if matches!(backend, "gurobi" | "copt") {
                format!(
                    "{backend} {version} is unavailable. Install it from the vendor, configure its license, and set {explicit}"
                )
            } else {
                format!(
                    "{backend} {version} is unavailable. Run rift setup --with {backend} or set {explicit}"
                )
            }
        })?
    };
    let load = || unsafe {
        #[cfg(target_os = "linux")]
        if backend == "highs" {
            use libloading::os::unix::{Library as UnixLibrary, RTLD_LAZY, RTLD_LOCAL};
            // The Linux HiGHS build registers exit handlers in the shared library.
            // Keep them mapped until the worker process has finished exiting.
            return UnixLibrary::open(Some(&path), RTLD_LAZY | RTLD_LOCAL | libc::RTLD_NODELETE)
                .map(Library::from);
        }
        Library::new(&path)
    };
    load().with_context(|| format!("load {}", path.display()))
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
