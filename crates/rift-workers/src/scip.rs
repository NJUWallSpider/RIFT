use crate::{
    NativeBackend, Options, Outcome, Output, api, bound_value, c_string, callback, finite, library,
    native_sense,
};
use anyhow::{Result, ensure};
use libloading::Library;
use rift_core::{
    miplib::{Model, VariableKind},
    protocol::WorkerStatus,
};
#[cfg(test)]
use std::ffi::CStr;
use std::{
    ffi::{CString, c_char, c_void},
    path::PathBuf,
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};

type Ptr = *mut c_void;
type EventInit = unsafe extern "C" fn(Ptr, Ptr) -> i32;
type EventExec = unsafe extern "C" fn(Ptr, Ptr, Ptr, Ptr) -> i32;
type Log = unsafe extern "C" fn(Ptr, Ptr, *const c_char);
type LogFree = unsafe extern "C" fn(Ptr) -> i32;

api!(Api {
    major: unsafe extern "C" fn() -> i32 = "SCIPmajorVersion",
    minor: unsafe extern "C" fn() -> i32 = "SCIPminorVersion",
    patch: unsafe extern "C" fn() -> i32 = "SCIPtechVersion",
    create: unsafe extern "C" fn(*mut Ptr) -> i32 = "SCIPcreate",
    free: unsafe extern "C" fn(*mut Ptr) -> i32 = "SCIPfree",
    plugins: unsafe extern "C" fn(Ptr) -> i32 = "SCIPincludeDefaultPlugins",
    create_problem: unsafe extern "C" fn(Ptr, *const c_char) -> i32 = "SCIPcreateProbBasic",
    set_sense: unsafe extern "C" fn(Ptr, i32) -> i32 = "SCIPsetObjsense",
    add_offset: unsafe extern "C" fn(Ptr, f64) -> i32 = "SCIPaddOrigObjoffset",
    create_var: unsafe extern "C" fn(Ptr, *mut Ptr, *const c_char, f64, f64, f64, i32) -> i32 = "SCIPcreateVarBasic",
    add_var: unsafe extern "C" fn(Ptr, Ptr) -> i32 = "SCIPaddVar",
    release_var: unsafe extern "C" fn(Ptr, *mut Ptr) -> i32 = "SCIPreleaseVar",
    create_row: unsafe extern "C" fn(Ptr, *mut Ptr, *const c_char, i32, *mut Ptr, *mut f64, f64, f64) -> i32 = "SCIPcreateConsBasicLinear",
    add_row: unsafe extern "C" fn(Ptr, Ptr) -> i32 = "SCIPaddCons",
    release_row: unsafe extern "C" fn(Ptr, *mut Ptr) -> i32 = "SCIPreleaseCons",
    row_size: unsafe extern "C" fn(Ptr, Ptr) -> i32 = "SCIPgetNVarsLinear",
    infinity: unsafe extern "C" fn(Ptr) -> f64 = "SCIPinfinity",
    real_param: unsafe extern "C" fn(Ptr, *const c_char, f64) -> i32 = "SCIPsetRealParam",
    bool_param: unsafe extern "C" fn(Ptr, *const c_char, u32) -> i32 = "SCIPsetBoolParam",
    solve: unsafe extern "C" fn(Ptr) -> i32 = "SCIPsolve",
    status: unsafe extern "C" fn(Ptr) -> i32 = "SCIPgetStatus",
    dual_bound: unsafe extern "C" fn(Ptr) -> f64 = "SCIPgetDualbound",
    nodes: unsafe extern "C" fn(Ptr) -> i64 = "SCIPgetNTotalNodes",
    best_sol: unsafe extern "C" fn(Ptr) -> Ptr = "SCIPgetBestSol",
    solution_objective: unsafe extern "C" fn(Ptr, Ptr) -> f64 = "SCIPgetSolOrigObj",
    solution_value: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> f64 = "SCIPgetSolVal",
    interrupt: unsafe extern "C" fn(Ptr) -> i32 = "SCIPinterruptSolve",
    include_event: unsafe extern "C" fn(Ptr, *mut Ptr, *const c_char, *const c_char, Option<EventExec>, Ptr) -> i32 = "SCIPincludeEventhdlrBasic",
    event_init: unsafe extern "C" fn(Ptr, Ptr, Option<EventInit>) -> i32 = "SCIPsetEventhdlrInit",
    event_exit: unsafe extern "C" fn(Ptr, Ptr, Option<EventInit>) -> i32 = "SCIPsetEventhdlrExit",
    catch_event: unsafe extern "C" fn(Ptr, u64, Ptr, Ptr, *mut i32) -> i32 = "SCIPcatchEvent",
    drop_event: unsafe extern "C" fn(Ptr, u64, Ptr, Ptr, i32) -> i32 = "SCIPdropEvent",
    event_type: unsafe extern "C" fn(Ptr) -> u64 = "SCIPeventGetType",
    event_sol: unsafe extern "C" fn(Ptr) -> Ptr = "SCIPeventGetSol",
    create_message: unsafe extern "C" fn(*mut Ptr, u32, *const c_char, u32, Option<Log>, Option<Log>, Option<Log>, Option<LogFree>, Ptr) -> i32 = "SCIPmessagehdlrCreate",
    set_message: unsafe extern "C" fn(Ptr, Ptr) -> i32 = "SCIPsetMessagehdlr",
    release_message: unsafe extern "C" fn(*mut Ptr) -> i32 = "SCIPmessagehdlrRelease",
});

const OK: i32 = 1;
const NODE_FOCUSED: u64 = 0x0000080000;
const DUAL_IMPROVED: u64 = 0x0001000000;
const BEST_SOLUTION: u64 = 0x0010000000;
const EVENTS: u64 = NODE_FOCUSED | DUAL_IMPROVED | BEST_SOLUTION;

#[cfg(test)]
pub(crate) fn round_trip_mps(input: &CStr, output: &CStr) -> Result<()> {
    api!(MpsIo {
        read: unsafe extern "C" fn(Ptr, *const c_char, *const c_char) -> i32 = "SCIPreadProb",
        write: unsafe extern "C" fn(Ptr, *const c_char, *const c_char, u32) -> i32 = "SCIPwriteOrigProblem",
    });
    let scip = Scip::open()?;
    let instance = Instance::new(&scip.api)?;
    let mps = MpsIo::load(&scip._library)?;
    unsafe {
        checked(
            (mps.read)(instance.ptr, input.as_ptr(), c"mps".as_ptr()),
            "read MPS",
        )?;
        checked(
            (mps.write)(instance.ptr, output.as_ptr(), c"mps".as_ptr(), 0),
            "write MPS",
        )
    }
}

pub struct Scip {
    api: Api,
    _library: Library,
}

impl NativeBackend for Scip {
    const NAME: &'static str = "scip";

    fn open() -> Result<Self> {
        let additional = [PathBuf::from("/opt/scip/lib")];
        let _library = library(
            "RIFT_SCIP_LIBRARY",
            "libscip",
            &["SCIPOPTDIR", "SCIP_HOME"],
            additional,
        )?;
        let api = Api::load(&_library)?;
        Ok(Self { api, _library })
    }

    fn version(&self) -> Result<String> {
        let api = &self.api;
        Ok(unsafe { format!("{}.{}.{}", (api.major)(), (api.minor)(), (api.patch)()) })
    }

    fn solver_symbol(&self) -> *const c_void {
        self.api.solve as *const c_void
    }

    fn solve(&mut self, model: &Model, options: &Options, output: &Output) -> Result<Outcome> {
        let api = &self.api;
        let mut context = CallbackContext {
            api,
            output,
            variables: Vec::new(),
            infinity: f64::INFINITY,
        };
        let _registration = CallbackRegistration::new(ptr::from_mut(&mut context).cast())?;
        let instance = Instance::new(api)?;
        let infinity = unsafe { (api.infinity)(instance.ptr) };
        context.infinity = infinity;
        instance.install_events()?;
        instance.install_messages()?;
        instance.load(model, &mut context.variables, infinity)?;
        // SCIPsolve uses one tree and one LP engine. Concurrent SCIP solving has
        // a separate plugin lifecycle and would change the event stream.
        output.log("SCIP uses one native solve thread\n");
        unsafe {
            checked(
                (api.bool_param)(instance.ptr, c"misc/catchctrlc".as_ptr(), 0),
                "configure signals",
            )?;
            checked(
                (api.real_param)(instance.ptr, c"limits/gap".as_ptr(), 0.0),
                "configure relative gap",
            )?;
            checked(
                (api.real_param)(instance.ptr, c"limits/absgap".as_ptr(), 0.0),
                "configure absolute gap",
            )?;
            checked(
                (api.real_param)(
                    instance.ptr,
                    c"limits/time".as_ptr(),
                    options.seconds_remaining(),
                ),
                "configure time limit",
            )?;
            checked((api.solve)(instance.ptr), "solve")?;
        }
        instance.outcome(&context.variables, infinity)
    }
}

struct Instance<'a> {
    ptr: Ptr,
    api: &'a Api,
}

impl<'a> Instance<'a> {
    fn new(api: &'a Api) -> Result<Self> {
        let mut instance = Self {
            ptr: ptr::null_mut(),
            api,
        };
        checked(
            unsafe { (api.create)(&mut instance.ptr) },
            "create instance",
        )?;
        checked(
            unsafe { (api.plugins)(instance.ptr) },
            "load default plugins",
        )?;
        Ok(instance)
    }

    fn load(&self, model: &Model, variables: &mut Vec<Ptr>, infinity: f64) -> Result<()> {
        let api = self.api;
        unsafe {
            checked(
                (api.create_problem)(self.ptr, c"rift".as_ptr()),
                "create problem",
            )?;
            checked(
                (api.set_sense)(self.ptr, native_sense(model.sense)),
                "set objective sense",
            )?;
            checked(
                (api.add_offset)(self.ptr, model.objective_offset),
                "set objective offset",
            )?;
        }
        for (index, (column, &cost)) in model.columns.iter().zip(&model.objective).enumerate() {
            let name = CString::new(format!("x{index}"))?;
            let mut var = ptr::null_mut();
            let kind = if column.kind == VariableKind::Integer {
                1
            } else {
                3
            };
            unsafe {
                checked(
                    (api.create_var)(
                        self.ptr,
                        &mut var,
                        name.as_ptr(),
                        bound_value(column.lower, infinity)?,
                        bound_value(column.upper, infinity)?,
                        cost,
                        kind,
                    ),
                    "create original variable",
                )?;
                let add = (api.add_var)(self.ptr, var);
                if add == OK {
                    variables.push(var);
                }
                let release = (api.release_var)(self.ptr, &mut var);
                checked(add, "add variable")?;
                checked(release, "release initial variable ownership")?;
            }
        }
        let mut vars = Vec::new();
        let mut values = Vec::new();
        for (index, row) in model.rows.iter().enumerate() {
            vars.clear();
            values.clear();
            for (column, value) in model.matrix.row(index) {
                vars.push(variables[column]);
                values.push(value);
            }
            let name = CString::new(format!("r{index}"))?;
            let mut constraint = ptr::null_mut();
            unsafe {
                let size = i32::try_from(vars.len())?;
                checked(
                    (api.create_row)(
                        self.ptr,
                        &mut constraint,
                        name.as_ptr(),
                        size,
                        vars.as_mut_ptr(),
                        values.as_mut_ptr(),
                        bound_value(row.lower, infinity)?,
                        bound_value(row.upper, infinity)?,
                    ),
                    "create original linear row",
                )?;
                let observed = (api.row_size)(self.ptr, constraint);
                let add = (api.add_row)(self.ptr, constraint);
                let release = (api.release_row)(self.ptr, &mut constraint);
                checked(add, "add row")?;
                checked(release, "release initial constraint ownership")?;
                ensure!(
                    observed == size,
                    "SCIP discarded original matrix coefficients"
                );
            }
        }
        Ok(())
    }

    fn install_events(&self) -> Result<()> {
        let api = self.api;
        let mut handle = ptr::null_mut();
        unsafe {
            checked(
                (api.include_event)(
                    self.ptr,
                    &mut handle,
                    c"rift".as_ptr(),
                    c"RIFT progress events".as_ptr(),
                    Some(progress),
                    ptr::null_mut(),
                ),
                "install event handler",
            )?;
            checked(
                (api.event_init)(self.ptr, handle, Some(init_events)),
                "set event init",
            )?;
            checked(
                (api.event_exit)(self.ptr, handle, Some(exit_events)),
                "set event exit",
            )?;
        }
        Ok(())
    }

    fn install_messages(&self) -> Result<()> {
        let api = self.api;
        let mut handle = ptr::null_mut();
        unsafe {
            checked(
                (api.create_message)(
                    &mut handle,
                    1,
                    ptr::null(),
                    0,
                    Some(log),
                    Some(log),
                    Some(log),
                    None,
                    ptr::null_mut(),
                ),
                "create log handler",
            )?;
            let result = (api.set_message)(self.ptr, handle);
            let release = (api.release_message)(&mut handle);
            checked(result, "install log handler")?;
            checked(release, "release initial log handler ownership")?;
        }
        Ok(())
    }

    fn outcome(&self, variables: &[Ptr], infinity: f64) -> Result<Outcome> {
        let api = self.api;
        let raw = unsafe { (api.status)(self.ptr) };
        let status = match raw {
            1 => WorkerStatus::Optimal,
            2 => WorkerStatus::Infeasible,
            3 => WorkerStatus::Unbounded,
            4 => WorkerStatus::InfeasibleOrUnbounded,
            10 | 11 => WorkerStatus::Interrupted,
            20..=30 => WorkerStatus::Limit,
            _ => WorkerStatus::Other,
        };
        let bound = if matches!(
            status,
            WorkerStatus::Optimal | WorkerStatus::Limit | WorkerStatus::Interrupted
        ) {
            finite(unsafe { (api.dual_bound)(self.ptr) }, infinity)
        } else {
            None
        };
        let solution = unsafe { (api.best_sol)(self.ptr) };
        let solution = (!solution.is_null())
            .then(|| {
                crate::Candidate::new(
                    unsafe { (api.solution_objective)(self.ptr, solution) },
                    original_values(api, self.ptr, solution, variables),
                )
            })
            .transpose()?;
        Ok(Outcome {
            status,
            native_status: format!("SCIP_STATUS({raw})"),
            bound,
            solution,
        })
    }
}

impl Drop for Instance<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.api.free)(&mut self.ptr) };
        }
    }
}

struct CallbackContext<'a> {
    api: &'a Api,
    output: &'a Output,
    variables: Vec<Ptr>,
    infinity: f64,
}

// SCIP passes no application pointer to handler initialization. Registration
// is scoped to one live SCIP instance; its destructor runs before the guard.
static CONTEXT: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

struct CallbackRegistration;

impl CallbackRegistration {
    fn new(context: Ptr) -> Result<Self> {
        ensure!(
            CONTEXT
                .compare_exchange(
                    ptr::null_mut(),
                    context,
                    Ordering::AcqRel,
                    Ordering::Acquire
                )
                .is_ok(),
            "one SCIP instance per worker process"
        );
        Ok(Self)
    }
}

impl Drop for CallbackRegistration {
    fn drop(&mut self) {
        CONTEXT.store(ptr::null_mut(), Ordering::Release);
    }
}

unsafe extern "C" fn init_events(scip: Ptr, handler: Ptr) -> i32 {
    callback(0, || {
        let raw = CONTEXT.load(Ordering::Acquire);
        let context = unsafe { &*raw.cast::<CallbackContext<'_>>() };
        unsafe { (context.api.catch_event)(scip, EVENTS, handler, raw, ptr::null_mut()) }
    })
}

unsafe extern "C" fn exit_events(scip: Ptr, handler: Ptr) -> i32 {
    callback(0, || {
        let raw = CONTEXT.load(Ordering::Acquire);
        let context = unsafe { &*raw.cast::<CallbackContext<'_>>() };
        unsafe { (context.api.drop_event)(scip, EVENTS, handler, raw, -1) }
    })
}

unsafe extern "C" fn progress(scip: Ptr, _handler: Ptr, event: Ptr, raw: Ptr) -> i32 {
    callback(0, || {
        let context = unsafe { &*raw.cast::<CallbackContext<'_>>() };
        let api = context.api;
        if context.output.cancelled() {
            unsafe { (api.interrupt)(scip) };
        }
        let kind = unsafe { (api.event_type)(event) };
        let bound = unsafe { (api.dual_bound)(scip) };
        let nodes = u64::try_from(unsafe { (api.nodes)(scip) }).ok();
        context
            .output
            .progress(finite(bound, context.infinity), nodes);
        if kind == BEST_SOLUTION {
            let solution = unsafe { (api.event_sol)(event) };
            if !solution.is_null() {
                context.output.incumbent(
                    unsafe { (api.solution_objective)(scip, solution) },
                    original_values(api, scip, solution, &context.variables),
                );
            }
        }
        OK
    })
}

unsafe extern "C" fn log(_handler: Ptr, _file: Ptr, text: *const c_char) {
    callback((), || {
        let raw = CONTEXT.load(Ordering::Acquire);
        if let Some(context) = unsafe { raw.cast::<CallbackContext<'_>>().as_ref() }
            && let Some(text) = c_string(text)
        {
            context.output.log(&text);
        }
    });
}

fn original_values(api: &Api, scip: Ptr, solution: Ptr, vars: &[Ptr]) -> Vec<f64> {
    vars.iter()
        .map(|&variable| unsafe { (api.solution_value)(scip, solution, variable) })
        .collect()
}

fn checked(code: i32, operation: &str) -> Result<()> {
    ensure!(code == OK, "SCIP {operation} failed ({code})");
    Ok(())
}
