use crate::{
    NativeBackend, Options, Outcome, Output, api, bound_value, c_string, callback, finite, library,
    native_sense,
};
use anyhow::{Context, Result, bail, ensure};
use libloading::Library;
use rift_core::{
    miplib::{Model, VariableKind},
    protocol::WorkerStatus,
};
use std::{
    ffi::{CStr, c_char, c_void},
    path::{Path, PathBuf},
    ptr,
};

type Ptr = *mut c_void;
type ProgressCallback = unsafe extern "C" fn(Ptr, Ptr, i32, Ptr) -> i32;

#[cfg(test)]
pub(crate) fn round_trip_mps(input: &CStr, output: &CStr) -> Result<()> {
    api!(MpsIo {
        read: unsafe extern "C" fn(Ptr, *const c_char, *mut Ptr) -> i32 = "GRBreadmodel",
        write: unsafe extern "C" fn(Ptr, *const c_char) -> i32 = "GRBwrite",
    });
    let gurobi = Gurobi::open()?;
    let env = Environment::start(&gurobi.api)?;
    let mps = MpsIo::load(&gurobi._library)?;
    let mut problem = Problem {
        ptr: ptr::null_mut(),
        env: &env,
    };
    unsafe {
        env.checked(
            (mps.read)(env.ptr, input.as_ptr(), &mut problem.ptr),
            "read MPS",
        )?;
        env.checked((mps.write)(problem.ptr, output.as_ptr()), "write MPS")
    }
}

api!(Api {
    version: unsafe extern "C" fn(*mut i32, *mut i32, *mut i32) = "GRBversion",
    empty_env: unsafe extern "C" fn(*mut Ptr) -> i32 = "GRBemptyenv",
    start_env: unsafe extern "C" fn(Ptr) -> i32 = "GRBstartenv",
    free_env: unsafe extern "C" fn(Ptr) = "GRBfreeenv",
    error_message: unsafe extern "C" fn(Ptr) -> *const c_char = "GRBgeterrormsg",
    set_int_param: unsafe extern "C" fn(Ptr, *const c_char, i32) -> i32 = "GRBsetintparam",
    set_double_param: unsafe extern "C" fn(Ptr, *const c_char, f64) -> i32 = "GRBsetdblparam",
    new_model: unsafe extern "C" fn(Ptr, *mut Ptr, *const c_char, i32, *mut f64, *mut f64, *mut f64, *mut c_char, *mut *mut c_char) -> i32 = "GRBnewmodel",
    free_model: unsafe extern "C" fn(Ptr) = "GRBfreemodel",
    update: unsafe extern "C" fn(Ptr) -> i32 = "GRBupdatemodel",
    add_rows: unsafe extern "C" fn(Ptr, i32, i32, *mut i32, *mut i32, *mut f64, *mut c_char, *mut f64, *mut *mut c_char) -> i32 = "GRBaddconstrs",
    set_int_attr: unsafe extern "C" fn(Ptr, *const c_char, i32) -> i32 = "GRBsetintattr",
    set_double_attr: unsafe extern "C" fn(Ptr, *const c_char, f64) -> i32 = "GRBsetdblattr",
    int_attr: unsafe extern "C" fn(Ptr, *const c_char, *mut i32) -> i32 = "GRBgetintattr",
    double_attr: unsafe extern "C" fn(Ptr, *const c_char, *mut f64) -> i32 = "GRBgetdblattr",
    array_attr: unsafe extern "C" fn(Ptr, *const c_char, i32, i32, *mut f64) -> i32 = "GRBgetdblattrarray",
    optimize: unsafe extern "C" fn(Ptr) -> i32 = "GRBoptimize",
    set_callback: unsafe extern "C" fn(Ptr, Option<ProgressCallback>, Ptr) -> i32 = "GRBsetcallbackfunc",
    callback_data: unsafe extern "C" fn(Ptr, i32, i32, Ptr) -> i32 = "GRBcbget",
    terminate: unsafe extern "C" fn(Ptr) = "GRBterminate",
});

const INF: f64 = 1e100;
const MIP: i32 = 3;
const MIPSOL: i32 = 4;
const MESSAGE: i32 = 6;
const MIP_OBJBND: i32 = 3001;
const MIP_NODCNT: i32 = 3002;
const MIPSOL_SOL: i32 = 4001;
const MIPSOL_OBJ: i32 = 4002;
const MESSAGE_STRING: i32 = 6001;

pub struct Gurobi {
    api: Api,
    _library: Library,
}

impl NativeBackend for Gurobi {
    const NAME: &'static str = "gurobi";

    fn open() -> Result<Self> {
        let _library = gurobi_library()?;
        let api = Api::load(&_library)?;
        Ok(Self { api, _library })
    }

    fn version(&self) -> Result<String> {
        let (mut major, mut minor, mut patch) = (0, 0, 0);
        unsafe { (self.api.version)(&mut major, &mut minor, &mut patch) };
        Ok(format!("{major}.{minor}.{patch}"))
    }

    fn solver_symbol(&self) -> *const c_void {
        self.api.optimize as *const c_void
    }

    fn probe(&self) -> Result<()> {
        Environment::start(&self.api).map(drop)
    }

    fn solve(&mut self, model: &Model, options: &Options, output: &Output) -> Result<Outcome> {
        let api = &self.api;
        let mut context = CallbackContext {
            api,
            output,
            columns: model.columns.len(),
        };
        let env = Environment::start(api)?;
        env.integer(c"Threads", options.threads)?;
        env.integer(c"DualReductions", 0)?;
        env.double(c"MIPGap", 0.0)?;
        env.double(c"MIPGapAbs", 0.0)?;
        env.double(c"TimeLimit", options.seconds_remaining())?;
        let problem = Problem::load(&env, model)?;
        unsafe {
            env.checked(
                (api.set_callback)(
                    problem.ptr,
                    Some(progress),
                    ptr::from_mut(&mut context).cast(),
                ),
                "register callback",
            )?;
            env.checked((api.optimize)(problem.ptr), "optimize")?;
            env.checked(
                (api.set_callback)(problem.ptr, None, ptr::null_mut()),
                "clear callback",
            )?;
        }
        problem.outcome(model)
    }
}

struct Environment<'a> {
    ptr: Ptr,
    api: &'a Api,
}

impl<'a> Environment<'a> {
    fn start(api: &'a Api) -> Result<Self> {
        let mut env = Self {
            ptr: ptr::null_mut(),
            api,
        };
        let code = unsafe { (api.empty_env)(&mut env.ptr) };
        env.checked(code, "create environment")?;
        env.integer(c"LogToConsole", 0)?;
        env.checked(
            unsafe { (api.start_env)(env.ptr) },
            "start licensed environment",
        )?;
        Ok(env)
    }

    fn integer(&self, param: &CStr, value: i32) -> Result<()> {
        self.checked(
            unsafe { (self.api.set_int_param)(self.ptr, param.as_ptr(), value) },
            &param.to_string_lossy(),
        )
    }

    fn double(&self, param: &CStr, value: f64) -> Result<()> {
        self.checked(
            unsafe { (self.api.set_double_param)(self.ptr, param.as_ptr(), value) },
            &param.to_string_lossy(),
        )
    }

    fn checked(&self, code: i32, operation: &str) -> Result<()> {
        if code != 0 {
            let detail = (!self.ptr.is_null())
                .then(|| c_string(unsafe { (self.api.error_message)(self.ptr) }))
                .flatten();
            bail!("Gurobi {operation}: {code} {}", detail.unwrap_or_default());
        }
        Ok(())
    }
}

impl Drop for Environment<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.api.free_env)(self.ptr) };
        }
    }
}

struct Problem<'a> {
    ptr: Ptr,
    env: &'a Environment<'a>,
}

impl<'a> Problem<'a> {
    fn load(env: &'a Environment<'a>, model: &Model) -> Result<Self> {
        let mut problem = Self {
            ptr: ptr::null_mut(),
            env,
        };
        let api = env.api;
        let mut objective = model.objective.clone();
        let mut lower = model
            .columns
            .iter()
            .map(|c| bound_value(c.lower, INF))
            .collect::<Result<Vec<_>>>()?;
        let mut upper = model
            .columns
            .iter()
            .map(|c| bound_value(c.upper, INF))
            .collect::<Result<Vec<_>>>()?;
        let mut types: Vec<c_char> = model
            .columns
            .iter()
            .map(|c| {
                if c.kind == VariableKind::Integer {
                    b'I' as c_char
                } else {
                    b'C' as c_char
                }
            })
            .collect();
        let columns = i32::try_from(model.columns.len())?;
        unsafe {
            let code = (api.new_model)(
                env.ptr,
                &mut problem.ptr,
                c"rift".as_ptr(),
                columns,
                objective.as_mut_ptr(),
                lower.as_mut_ptr(),
                upper.as_mut_ptr(),
                types.as_mut_ptr(),
                ptr::null_mut(),
            );
            env.checked(code, "load original columns")?;
            env.checked(
                (api.set_int_attr)(
                    problem.ptr,
                    c"ModelSense".as_ptr(),
                    native_sense(model.sense),
                ),
                "set objective sense",
            )?;
            env.checked(
                (api.set_double_attr)(problem.ptr, c"ObjCon".as_ptr(), model.objective_offset),
                "set objective offset",
            )?;
        }
        let mut rows = Rows::new(model)?;
        unsafe {
            let expected = i32::try_from(rows.indices.len())?;
            env.checked(
                (api.add_rows)(
                    problem.ptr,
                    i32::try_from(rows.offsets.len())?,
                    expected,
                    rows.offsets.as_mut_ptr(),
                    rows.indices.as_mut_ptr(),
                    rows.values.as_mut_ptr(),
                    rows.senses.as_mut_ptr(),
                    rows.rhs.as_mut_ptr(),
                    ptr::null_mut(),
                ),
                "load original rows",
            )?;
            env.checked((api.update)(problem.ptr), "update canonical model")?;
            ensure!(
                problem.integer(c"NumNZs")? == expected,
                "Gurobi discarded original matrix coefficients"
            );
        }
        Ok(problem)
    }

    fn integer(&self, name: &CStr) -> Result<i32> {
        let mut value = 0;
        self.env.checked(
            unsafe { (self.env.api.int_attr)(self.ptr, name.as_ptr(), &mut value) },
            "read integer attribute",
        )?;
        Ok(value)
    }

    fn outcome(&self, model: &Model) -> Result<Outcome> {
        let raw = self.integer(c"Status")?;
        let status = match raw {
            2 => WorkerStatus::Optimal,
            3 => WorkerStatus::Infeasible,
            4 => WorkerStatus::InfeasibleOrUnbounded,
            5 => WorkerStatus::Unbounded,
            6..=10 | 15..=17 => WorkerStatus::Limit,
            11 => WorkerStatus::Interrupted,
            _ => WorkerStatus::Other,
        };
        let mut solution = (self.integer(c"SolCount")? > 0).then(|| vec![0.0; model.columns.len()]);
        if let Some(values) = &mut solution {
            let code = unsafe {
                (self.env.api.array_attr)(
                    self.ptr,
                    c"X".as_ptr(),
                    0,
                    i32::try_from(values.len())?,
                    values.as_mut_ptr(),
                )
            };
            self.env.checked(code, "read original incumbent")?;
        }
        let bound = if matches!(
            status,
            WorkerStatus::Optimal | WorkerStatus::Limit | WorkerStatus::Interrupted
        ) {
            let mut bound = f64::NAN;
            let code =
                unsafe { (self.env.api.double_attr)(self.ptr, c"ObjBound".as_ptr(), &mut bound) };
            (code == 0).then(|| finite(bound, INF)).flatten()
        } else {
            None
        };
        let solution = solution
            .map(|values| {
                let mut objective = f64::NAN;
                self.env.checked(
                    unsafe {
                        (self.env.api.double_attr)(self.ptr, c"ObjVal".as_ptr(), &mut objective)
                    },
                    "read solution objective",
                )?;
                crate::Candidate::new(objective, values)
            })
            .transpose()?;
        Ok(Outcome {
            status,
            native_status: format!("GRB_STATUS({raw})"),
            bound,
            solution,
        })
    }
}

impl Drop for Problem<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.env.api.free_model)(self.ptr) };
        }
    }
}

struct Rows {
    offsets: Vec<i32>,
    indices: Vec<i32>,
    values: Vec<f64>,
    senses: Vec<c_char>,
    rhs: Vec<f64>,
}

impl Rows {
    fn new(model: &Model) -> Result<Self> {
        let mut result = Self {
            offsets: Vec::new(),
            indices: Vec::new(),
            values: Vec::new(),
            senses: Vec::new(),
            rhs: Vec::new(),
        };
        for (index, row) in model.rows.iter().enumerate() {
            if row.lower == row.upper {
                result.append(model, index, b'=', row.lower)?;
            } else {
                // Two inequalities preserve the original column count for the
                // MIPSOL_SOL array. Native range constraints add a slack column.
                if row.lower.is_finite() {
                    result.append(model, index, b'>', row.lower)?;
                }
                if row.upper.is_finite() {
                    result.append(model, index, b'<', row.upper)?;
                }
            }
        }
        Ok(result)
    }

    fn append(&mut self, model: &Model, index: usize, sense: u8, rhs: f64) -> Result<()> {
        self.offsets.push(i32::try_from(self.indices.len())?);
        self.senses.push(sense as c_char);
        self.rhs.push(bound_value(rhs, INF)?);
        for (column, coefficient) in model.matrix.row(index) {
            self.indices.push(i32::try_from(column)?);
            self.values.push(coefficient);
        }
        Ok(())
    }
}

struct CallbackContext<'a> {
    api: &'a Api,
    output: &'a Output,
    columns: usize,
}

unsafe extern "C" fn progress(model: Ptr, data: Ptr, where_: i32, context: Ptr) -> i32 {
    callback(1, || {
        // Gurobi supplies the context and callback-data pointers synchronously.
        let context = unsafe { &*context.cast::<CallbackContext<'_>>() };
        if context.output.cancelled() {
            unsafe { (context.api.terminate)(model) };
            return 0;
        }
        let get = |item, output| unsafe { (context.api.callback_data)(data, where_, item, output) };
        match where_ {
            MIP => {
                let (mut bound, mut nodes) = (f64::NAN, f64::NAN);
                let bound_ok = get(MIP_OBJBND, ptr::from_mut(&mut bound).cast()) == 0;
                let nodes_ok = get(MIP_NODCNT, ptr::from_mut(&mut nodes).cast()) == 0;
                context.output.progress(
                    bound_ok.then(|| finite(bound, INF)).flatten(),
                    (nodes_ok && nodes.is_finite() && nodes >= 0.0).then_some(nodes as u64),
                );
            }
            MIPSOL => {
                let mut values: Vec<f64> = vec![0.0; context.columns];
                let mut objective = f64::NAN;
                if get(MIPSOL_OBJ, ptr::from_mut(&mut objective).cast()) == 0
                    && get(MIPSOL_SOL, values.as_mut_ptr().cast()) == 0
                {
                    context.output.incumbent(objective, values);
                }
            }
            MESSAGE => {
                let mut text: *const c_char = ptr::null();
                if get(MESSAGE_STRING, ptr::from_mut(&mut text).cast()) == 0
                    && let Some(text) = c_string(text)
                {
                    context.output.log(&text);
                }
            }
            _ => {}
        }
        0
    })
}

fn gurobi_library() -> Result<Library> {
    let mut directories = Vec::new();
    if let Some(home) = std::env::var_os("GUROBI_HOME") {
        directories.push(PathBuf::from(home).join("lib"));
    }
    if let Ok(installs) = std::fs::read_dir("/Library") {
        directories.extend(
            installs
                .filter_map(Result::ok)
                .filter(|item| item.file_name().to_string_lossy().starts_with("gurobi"))
                .map(|item| item.path().join("macos_universal2/lib")),
        );
    }
    if std::env::var_os("RIFT_GUROBI_LIBRARY").is_none() {
        let mut candidates = Vec::new();
        for directory in directories {
            let Ok(files) = std::fs::read_dir(directory) else {
                continue;
            };
            candidates.extend(files.filter_map(Result::ok).filter_map(|file| {
                let path = file.path();
                let version = numeric_version(&path)?;
                Some((version, path))
            }));
        }
        if let Some((_, path)) = candidates.into_iter().max() {
            let sdk = unsafe { Library::new(&path) }
                .with_context(|| format!("load {}", path.display()))?;
            return Ok(sdk);
        }
    }
    library("RIFT_GUROBI_LIBRARY", "libgurobi", &["GUROBI_HOME"], [])
}

fn numeric_version(path: &Path) -> Option<u32> {
    let stem = path.file_stem()?.to_str()?.strip_prefix("libgurobi")?;
    stem.parse().ok()
}
