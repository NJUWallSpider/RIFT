use crate::{
    NativeBackend, Options, Outcome, Output, api, bound_value, c_string, callback, finite, is_mip,
    library, lp_bound, native_sense,
};
use anyhow::{Context, Result, ensure};
use libloading::Library;
use rift_core::{
    miplib::{Model, VariableKind},
    protocol::WorkerStatus,
};
use std::{
    ffi::{CStr, c_char, c_void},
    path::PathBuf,
    ptr,
};

type Ptr = *mut c_void;
type Callback = unsafe extern "C" fn(Ptr, Ptr, i32, Ptr) -> i32;
type LogCallback = unsafe extern "C" fn(*mut c_char, Ptr);

#[cfg(test)]
pub(crate) fn round_trip_mps(input: &CStr, output: &CStr) -> Result<()> {
    api!(MpsIo {
        read: unsafe extern "C" fn(Ptr, *const c_char) -> i32 = "COPT_ReadMps",
        write: unsafe extern "C" fn(Ptr, *const c_char) -> i32 = "COPT_WriteMps",
    });
    let copt = Copt::open()?;
    let env = Environment::open(&copt.api)?;
    let mps = MpsIo::load(&copt._library)?;
    let mut problem = Problem {
        ptr: ptr::null_mut(),
        api: &copt.api,
    };
    unsafe {
        checked(
            (copt.api.create_prob)(env.ptr, &mut problem.ptr),
            "create problem",
        )?;
        checked((mps.read)(problem.ptr, input.as_ptr()), "read MPS")?;
        checked((mps.write)(problem.ptr, output.as_ptr()), "write MPS")
    }
}

type Load = unsafe extern "C" fn(
    Ptr,
    i32,
    i32,
    i32,
    f64,
    *const f64,
    *const i32,
    *const i32,
    *const i32,
    *const f64,
    *const c_char,
    *const f64,
    *const f64,
    *const c_char,
    *const f64,
    *const f64,
    *const *const c_char,
    *const *const c_char,
) -> i32;

api!(Api {
    banner: unsafe extern "C" fn(*mut c_char, i32) -> i32 = "COPT_GetBanner",
    create_env: unsafe extern "C" fn(*mut Ptr) -> i32 = "COPT_CreateEnv",
    delete_env: unsafe extern "C" fn(*mut Ptr) -> i32 = "COPT_DeleteEnv",
    create_prob: unsafe extern "C" fn(Ptr, *mut Ptr) -> i32 = "COPT_CreateProb",
    delete_prob: unsafe extern "C" fn(*mut Ptr) -> i32 = "COPT_DeleteProb",
    load: Load = "COPT_LoadProb",
    solve: unsafe extern "C" fn(Ptr) -> i32 = "COPT_Solve",
    solve_lp: unsafe extern "C" fn(Ptr) -> i32 = "COPT_SolveLp",
    interrupt: unsafe extern "C" fn(Ptr) -> i32 = "COPT_Interrupt",
    solution: unsafe extern "C" fn(Ptr, *mut f64) -> i32 = "COPT_GetSolution",
    lp_solution: unsafe extern "C" fn(Ptr, *mut f64, *mut f64, *mut f64, *mut f64) -> i32 = "COPT_GetLpSolution",
    int_param: unsafe extern "C" fn(Ptr, *const c_char, i32) -> i32 = "COPT_SetIntParam",
    double_param: unsafe extern "C" fn(Ptr, *const c_char, f64) -> i32 = "COPT_SetDblParam",
    int_attr: unsafe extern "C" fn(Ptr, *const c_char, *mut i32) -> i32 = "COPT_GetIntAttr",
    double_attr: unsafe extern "C" fn(Ptr, *const c_char, *mut f64) -> i32 = "COPT_GetDblAttr",
    set_log: unsafe extern "C" fn(Ptr, Option<LogCallback>, Ptr) -> i32 = "COPT_SetLogCallback",
    set_callback: unsafe extern "C" fn(Ptr, Option<Callback>, i32, Ptr) -> i32 = "COPT_SetCallback",
    callback_info: unsafe extern "C" fn(Ptr, *const c_char, Ptr) -> i32 = "COPT_GetCallbackInfo",
});

const INF: f64 = 1e30;
const MIPSOL: i32 = 2;
const MIPNODE: i32 = 4;
const INCUMBENT: i32 = 8;

pub struct Copt {
    api: Api,
    _library: Library,
}

impl NativeBackend for Copt {
    const NAME: &'static str = "copt";

    fn open() -> Result<Self> {
        let library = library(
            "RIFT_COPT_LIBRARY",
            "libcopt",
            &["COPT_HOME"],
            [
                PathBuf::from("/Applications/copt80/lib"),
                PathBuf::from("/opt/copt80/lib"),
            ],
        )?;
        let api = Api::load(&library)?;
        Ok(Self {
            api,
            _library: library,
        })
    }

    fn version(&self) -> Result<String> {
        let mut buffer = [0 as c_char; 4096];
        checked(
            unsafe { (self.api.banner)(buffer.as_mut_ptr(), buffer.len() as i32) },
            "get version banner",
        )?;
        buffer[4095] = 0;
        let banner = c_string(buffer.as_ptr()).context("COPT version unavailable")?;
        let version = banner
            .split_whitespace()
            .find_map(|word| {
                let value = word.trim_start_matches('v').trim_end_matches('.');
                let mut parts = value.split('.');
                let fields = (&mut parts).take(3).collect::<Vec<_>>();
                (fields.len() == 3
                    && parts.next().is_none()
                    && fields.iter().all(|field| field.parse::<u32>().is_ok()))
                .then_some(value)
            })
            .context("COPT version unavailable")?;
        Ok(version.into())
    }

    fn solver_symbol(&self) -> *const c_void {
        self.api.solve as *const c_void
    }

    fn probe(&self) -> Result<()> {
        Environment::open(&self.api).map(drop)
    }

    fn solve(&mut self, model: &Model, options: &Options, output: &Output) -> Result<Outcome> {
        let api = &self.api;
        let mip = is_mip(model);
        let mut context = CallbackContext {
            api,
            output,
            columns: model.columns.len(),
            problem: ptr::null_mut(),
        };
        let env = Environment::open(api)?;
        let problem = Problem::load(&env, model)?;
        context.problem = problem.ptr;
        let context = ptr::from_mut(&mut context).cast();
        unsafe {
            checked(
                (api.int_param)(problem.ptr, c"Threads".as_ptr(), options.threads),
                "set threads",
            )?;
            checked(
                (api.int_param)(problem.ptr, c"LogToConsole".as_ptr(), 0),
                "set logging",
            )?;
            checked(
                (api.double_param)(problem.ptr, c"RelGap".as_ptr(), 0.0),
                "set RelGap",
            )?;
            checked(
                (api.double_param)(problem.ptr, c"AbsGap".as_ptr(), 0.0),
                "set AbsGap",
            )?;
            checked(
                (api.double_param)(
                    problem.ptr,
                    c"TimeLimit".as_ptr(),
                    options.seconds_remaining(),
                ),
                "set TimeLimit",
            )?;
            checked(
                (api.set_log)(problem.ptr, Some(log), context),
                "set log callback",
            )?;
            if mip {
                checked(
                    (api.set_callback)(
                        problem.ptr,
                        Some(progress),
                        MIPSOL | MIPNODE | INCUMBENT,
                        context,
                    ),
                    "set MIP callback",
                )?;
                checked((api.solve)(problem.ptr), "solve MILP")?;
            } else {
                checked((api.solve_lp)(problem.ptr), "solve LP")?;
            }
        }
        problem.outcome(model, mip)
    }
}

struct Environment<'a> {
    ptr: Ptr,
    api: &'a Api,
}

impl<'a> Environment<'a> {
    fn open(api: &'a Api) -> Result<Self> {
        let mut env = Self {
            ptr: ptr::null_mut(),
            api,
        };
        checked(
            unsafe { (api.create_env)(&mut env.ptr) },
            "create licensed environment",
        )?;
        Ok(env)
    }
}

impl Drop for Environment<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.api.delete_env)(&mut self.ptr) };
        }
    }
}

struct Problem<'a> {
    ptr: Ptr,
    api: &'a Api,
}

impl<'a> Problem<'a> {
    fn load(env: &'a Environment<'a>, model: &Model) -> Result<Self> {
        let api = env.api;
        let mut problem = Self {
            ptr: ptr::null_mut(),
            api,
        };
        checked(
            unsafe { (api.create_prob)(env.ptr, &mut problem.ptr) },
            "create problem",
        )?;
        let lower = model
            .columns
            .iter()
            .map(|c| bound_value(c.lower, INF))
            .collect::<Result<Vec<_>>>()?;
        let upper = model
            .columns
            .iter()
            .map(|c| bound_value(c.upper, INF))
            .collect::<Result<Vec<_>>>()?;
        let types: Vec<c_char> = model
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
        let columns = ColumnMatrix::new(model)?;
        let row_lower = model
            .rows
            .iter()
            .map(|row| bound_value(row.lower, INF))
            .collect::<Result<Vec<_>>>()?;
        let row_upper = model
            .rows
            .iter()
            .map(|row| bound_value(row.upper, INF))
            .collect::<Result<Vec<_>>>()?;
        checked(
            unsafe {
                (api.load)(
                    problem.ptr,
                    i32::try_from(model.columns.len())?,
                    i32::try_from(model.rows.len())?,
                    native_sense(model.sense),
                    model.objective_offset,
                    model.objective.as_ptr(),
                    columns.starts.as_ptr(),
                    columns.counts.as_ptr(),
                    columns.rows.as_ptr(),
                    columns.values.as_ptr(),
                    types.as_ptr(),
                    lower.as_ptr(),
                    upper.as_ptr(),
                    ptr::null(),
                    row_lower.as_ptr(),
                    row_upper.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                )
            },
            "load canonical model",
        )?;
        ensure!(
            problem.integer(c"Elems")? == i32::try_from(model.matrix.values.len())?,
            "COPT discarded original matrix coefficients"
        );
        Ok(problem)
    }

    fn integer(&self, name: &CStr) -> Result<i32> {
        let mut value = 0;
        checked(
            unsafe { (self.api.int_attr)(self.ptr, name.as_ptr(), &mut value) },
            &name.to_string_lossy(),
        )?;
        Ok(value)
    }

    fn outcome(&self, model: &Model, mip: bool) -> Result<Outcome> {
        let raw = self.integer(if mip { c"MipStatus" } else { c"LpStatus" })?;
        let status = match raw {
            1 => WorkerStatus::Optimal,
            2 => WorkerStatus::Infeasible,
            3 => WorkerStatus::Unbounded,
            4 if mip => WorkerStatus::InfeasibleOrUnbounded,
            6 | 8 | 11 => WorkerStatus::Limit,
            10 => WorkerStatus::Interrupted,
            _ => WorkerStatus::Other,
        };
        let mut solution = None;
        let mut bound = None;
        if mip {
            if self.integer(c"HasMipSol")? > 0 {
                let mut values = vec![0.0; model.columns.len()];
                checked(
                    unsafe { (self.api.solution)(self.ptr, values.as_mut_ptr()) },
                    "get original incumbent",
                )?;
                solution = Some(values);
            }
            if matches!(
                status,
                WorkerStatus::Optimal | WorkerStatus::Limit | WorkerStatus::Interrupted
            ) {
                let mut observed = f64::NAN;
                if unsafe { (self.api.double_attr)(self.ptr, c"BestBnd".as_ptr(), &mut observed) }
                    == 0
                {
                    bound = finite(observed, INF);
                }
            }
        } else if self.integer(c"HasLpSol")? > 0
            && matches!(status, WorkerStatus::Optimal | WorkerStatus::Unbounded)
        {
            let mut values = vec![0.0; model.columns.len()];
            let mut duals = vec![0.0; model.rows.len()];
            let mut reduced = vec![0.0; model.columns.len()];
            checked(
                unsafe {
                    (self.api.lp_solution)(
                        self.ptr,
                        values.as_mut_ptr(),
                        ptr::null_mut(),
                        duals.as_mut_ptr(),
                        reduced.as_mut_ptr(),
                    )
                },
                "get LP primal and dual",
            )?;
            if status == WorkerStatus::Optimal {
                bound = lp_bound(model, &reduced, &duals, INF);
            }
            solution = Some(values);
        }
        let solution = solution
            .map(|values| {
                let mut objective = f64::NAN;
                let attr = if mip { c"BestObj" } else { c"LpObjVal" };
                checked(
                    unsafe { (self.api.double_attr)(self.ptr, attr.as_ptr(), &mut objective) },
                    "read solution objective",
                )?;
                crate::Candidate::new(objective, values)
            })
            .transpose()?;
        Ok(Outcome {
            status,
            native_status: format!("COPT_{}STATUS({raw})", if mip { "MIP" } else { "LP" }),
            bound,
            solution,
        })
    }
}

impl Drop for Problem<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.api.delete_prob)(&mut self.ptr) };
        }
    }
}

struct ColumnMatrix {
    starts: Vec<i32>,
    counts: Vec<i32>,
    rows: Vec<i32>,
    values: Vec<f64>,
}

impl ColumnMatrix {
    fn new(model: &Model) -> Result<Self> {
        let size = model.matrix.values.len();
        i32::try_from(size)?;
        let mut counts = vec![0_i32; model.columns.len()];
        for &column in &model.matrix.indices {
            counts[column] += 1;
        }
        let mut next = 0;
        let starts = counts
            .iter()
            .map(|&count| {
                let start = next;
                next += count;
                start
            })
            .collect::<Vec<_>>();
        let mut offsets = starts.clone();
        let mut rows = vec![0_i32; size];
        let mut values = vec![0.0; size];
        for row in 0..model.rows.len() {
            for (column, value) in model.matrix.row(row) {
                let index = offsets[column] as usize;
                rows[index] = i32::try_from(row)?;
                values[index] = value;
                offsets[column] += 1;
            }
        }
        Ok(Self {
            starts,
            counts,
            rows,
            values,
        })
    }
}

struct CallbackContext<'a> {
    api: &'a Api,
    output: &'a Output,
    columns: usize,
    problem: Ptr,
}

unsafe extern "C" fn progress(problem: Ptr, callback_data: Ptr, kind: i32, data: Ptr) -> i32 {
    callback(1, || {
        let data = unsafe { &*data.cast::<CallbackContext<'_>>() };
        if data.output.cancelled() {
            unsafe { (data.api.interrupt)(problem) };
        }
        let get = |name: &CStr, target| unsafe {
            (data.api.callback_info)(callback_data, name.as_ptr(), target)
        };
        let mut bound = f64::NAN;
        if get(c"BestBnd", ptr::from_mut(&mut bound).cast()) == 0 {
            data.output.progress(finite(bound, INF), None);
        }
        if kind == INCUMBENT {
            let mut has_incumbent = 0_i32;
            if get(c"HasIncumbent", ptr::from_mut(&mut has_incumbent).cast()) == 0
                && has_incumbent != 0
            {
                let mut values: Vec<f64> = vec![0.0; data.columns];
                let mut objective = f64::NAN;
                if get(c"BestObj", ptr::from_mut(&mut objective).cast()) == 0
                    && get(c"Incumbent", values.as_mut_ptr().cast()) == 0
                {
                    data.output.incumbent(objective, values);
                }
            }
        }
        0
    })
}

unsafe extern "C" fn log(text: *mut c_char, data: Ptr) {
    callback((), || {
        let data = unsafe { &*data.cast::<CallbackContext<'_>>() };
        if let Some(text) = c_string(text) {
            data.output.log(&text);
        }
        if data.output.cancelled() {
            unsafe { (data.api.interrupt)(data.problem) };
        }
    });
}

fn checked(code: i32, operation: &str) -> Result<()> {
    ensure!(code == 0, "COPT {operation} failed ({code})");
    Ok(())
}
