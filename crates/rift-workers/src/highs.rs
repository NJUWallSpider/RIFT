mod injection;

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
    ptr,
};

type Ptr = *mut c_void;
type LogCallback = unsafe extern "C" fn(i32, *const c_char, *const c_void, Ptr, Ptr);
type PassLp = unsafe extern "C" fn(
    Ptr,
    i32,
    i32,
    i32,
    i32,
    i32,
    f64,
    *const f64,
    *const f64,
    *const f64,
    *const f64,
    *const f64,
    *const i32,
    *const i32,
    *const f64,
) -> i32;
type PassMip = unsafe extern "C" fn(
    Ptr,
    i32,
    i32,
    i32,
    i32,
    i32,
    f64,
    *const f64,
    *const f64,
    *const f64,
    *const f64,
    *const f64,
    *const i32,
    *const i32,
    *const f64,
    *const i32,
) -> i32;

api!(Api {
    create: unsafe extern "C" fn() -> Ptr = "Highs_create",
    destroy: unsafe extern "C" fn(Ptr) = "Highs_destroy",
    version: unsafe extern "C" fn() -> *const c_char = "Highs_version",
    int_size: unsafe extern "C" fn(Ptr) -> i32 = "Highs_getSizeofHighsInt",
    pass_lp: PassLp = "Highs_passLp",
    pass_mip: PassMip = "Highs_passMip",
    num_nz: unsafe extern "C" fn(Ptr) -> i32 = "Highs_getNumNz",
    run: unsafe extern "C" fn(Ptr) -> i32 = "Highs_run",
    set_bool: unsafe extern "C" fn(Ptr, *const c_char, i32) -> i32 = "Highs_setBoolOptionValue",
    set_int: unsafe extern "C" fn(Ptr, *const c_char, i32) -> i32 = "Highs_setIntOptionValue",
    set_double: unsafe extern "C" fn(Ptr, *const c_char, f64) -> i32 = "Highs_setDoubleOptionValue",
    get_double: unsafe extern "C" fn(Ptr, *const c_char, *mut f64) -> i32 = "Highs_getDoubleOptionValue",
    int_info: unsafe extern "C" fn(Ptr, *const c_char, *mut i32) -> i32 = "Highs_getIntInfoValue",
    double_info: unsafe extern "C" fn(Ptr, *const c_char, *mut f64) -> i32 = "Highs_getDoubleInfoValue",
    status: unsafe extern "C" fn(Ptr) -> i32 = "Highs_getModelStatus",
    solution: unsafe extern "C" fn(Ptr, *mut f64, *mut f64, *mut f64, *mut f64) -> i32 = "Highs_getSolution",
    set_callback: unsafe extern "C" fn(Ptr, Option<LogCallback>, Ptr) -> i32 = "Highs_setCallback",
    start_callback: unsafe extern "C" fn(Ptr, i32) -> i32 = "Highs_startCallback",
    set_callback_solution: unsafe extern "C" fn(Ptr, i32, *const f64) -> i32 = "Highs_setCallbackSolution",
    callback_item: unsafe extern "C" fn(*const c_void, *const c_char) -> *const c_void = "Highs_getCallbackDataOutItem",
});

const LOGGING: i32 = 0;
const SIMPLEX_INTERRUPT: i32 = 1;
const IPM_INTERRUPT: i32 = 2;
const IMPROVING_SOLUTION: i32 = 4;
const MIP_LOGGING: i32 = 5;
const MIP_INTERRUPT: i32 = 6;
const MIP_USER_SOLUTION: i32 = 9;
const FEASIBLE: i32 = 2;

pub struct Highs {
    api: Api,
    _library: Library,
}

impl NativeBackend for Highs {
    const NAME: &'static str = "highs";

    fn open() -> Result<Self> {
        let library = library(Self::NAME)?;
        let api = Api::load(&library)?;
        let highs = Instance::open(&api)?;
        // HiGHS advertises its integer ABI explicitly. This adapter uses the
        // standard 32-bit interface, with a checked conversion for all indices.
        ensure!(
            unsafe { (api.int_size)(highs.ptr) } == 4,
            "HiGHS SDK uses a nonstandard integer ABI"
        );
        drop(highs);
        Ok(Self {
            api,
            _library: library,
        })
    }

    fn version(&self) -> Result<String> {
        c_string(unsafe { (self.api.version)() }).context("HiGHS version unavailable")
    }

    fn solver_symbol(&self) -> *const c_void {
        self.api.run as *const c_void
    }

    fn solve(&mut self, model: &Model, options: &Options, output: &Output) -> Result<Outcome> {
        let api = &self.api;
        let mut context = CallbackContext {
            output,
            api,
            columns: model.columns.len(),
            infinity: f64::INFINITY,
            injections: None,
        };
        let highs = Instance::open(api)?;
        let mip = is_mip(model);
        if mip && let Some(dir) = &options.solution_dir {
            match injection::listen(dir.clone(), output.names.clone()) {
                Ok(pending) => context.injections = Some(pending),
                Err(error) => output.log(&format!(
                    "RIFT: HiGHS solution injection unavailable: {error}\n"
                )),
            }
        }
        let infinity = highs.double_option(c"infinite_bound")?;
        let infinite_cost = highs.double_option(c"infinite_cost")?;
        ensure!(
            model.objective.iter().all(|x| x.abs() < infinite_cost),
            "objective exceeds HiGHS's finite coefficient range"
        );
        context.infinity = infinity;
        // Callback data lives for the synchronous run and is released with the instance.
        unsafe {
            checked(
                (api.set_bool)(highs.ptr, c"log_to_console".as_ptr(), 0),
                "log_to_console",
            )?;
            checked(
                (api.set_double)(highs.ptr, c"small_matrix_value".as_ptr(), 1e-12),
                "small_matrix_value",
            )?;
            checked(
                (api.set_int)(highs.ptr, c"threads".as_ptr(), options.threads),
                "threads",
            )?;
            checked(
                (api.set_double)(highs.ptr, c"mip_rel_gap".as_ptr(), 0.0),
                "mip_rel_gap",
            )?;
            checked(
                (api.set_double)(highs.ptr, c"mip_abs_gap".as_ptr(), 0.0),
                "mip_abs_gap",
            )?;
            checked(
                (api.set_callback)(
                    highs.ptr,
                    Some(progress),
                    ptr::from_mut(&mut context).cast(),
                ),
                "set callback",
            )?;
            for kind in [LOGGING, SIMPLEX_INTERRUPT, IPM_INTERRUPT] {
                checked((api.start_callback)(highs.ptr, kind), "start callback")?;
            }
            if mip {
                if context.injections.is_some()
                    && (api.start_callback)(highs.ptr, MIP_USER_SOLUTION) < 0
                {
                    output.log("RIFT: HiGHS user solution callback unavailable.\n");
                }
                for kind in [IMPROVING_SOLUTION, MIP_LOGGING, MIP_INTERRUPT] {
                    checked((api.start_callback)(highs.ptr, kind), "start MIP callback")?;
                }
            }
        }
        highs.load(model, mip, infinity)?;
        unsafe {
            checked(
                (api.set_double)(
                    highs.ptr,
                    c"time_limit".as_ptr(),
                    options.seconds_remaining(),
                ),
                "time_limit",
            )?;
            checked((api.run)(highs.ptr), "solve")?;
            checked(
                (api.set_callback)(highs.ptr, None, ptr::null_mut()),
                "detach callback",
            )?;
        }
        highs.outcome(model, mip, infinity)
    }
}

struct Instance<'a> {
    ptr: Ptr,
    api: &'a Api,
}

impl<'a> Instance<'a> {
    fn open(api: &'a Api) -> Result<Self> {
        let ptr = unsafe { (api.create)() };
        ensure!(!ptr.is_null(), "HiGHS could not create an instance");
        Ok(Self { ptr, api })
    }

    fn double_option(&self, name: &CStr) -> Result<f64> {
        let mut value = 0.0;
        checked(
            unsafe { (self.api.get_double)(self.ptr, name.as_ptr(), &mut value) },
            "read option",
        )?;
        Ok(value)
    }

    fn int_info(&self, name: &CStr) -> Option<i32> {
        let mut value = 0;
        let code = unsafe { (self.api.int_info)(self.ptr, name.as_ptr(), &mut value) };
        (code == 0).then_some(value)
    }

    fn load(&self, model: &Model, mip: bool, infinity: f64) -> Result<()> {
        let lc = model
            .columns
            .iter()
            .map(|c| bound_value(c.lower, infinity))
            .collect::<Result<Vec<_>>>()?;
        let uc = model
            .columns
            .iter()
            .map(|c| bound_value(c.upper, infinity))
            .collect::<Result<Vec<_>>>()?;
        let lr = model
            .rows
            .iter()
            .map(|r| bound_value(r.lower, infinity))
            .collect::<Result<Vec<_>>>()?;
        let ur = model
            .rows
            .iter()
            .map(|r| bound_value(r.upper, infinity))
            .collect::<Result<Vec<_>>>()?;
        let offsets = model
            .matrix
            .offsets
            .iter()
            .map(|&i| i32::try_from(i))
            .collect::<Result<Vec<_>, _>>()?;
        let indices = model
            .matrix
            .indices
            .iter()
            .map(|&i| i32::try_from(i))
            .collect::<Result<Vec<_>, _>>()?;
        let (columns, rows, nonzeros) = (
            i32::try_from(model.columns.len())?,
            i32::try_from(model.rows.len())?,
            i32::try_from(model.matrix.values.len())?,
        );
        let sense = native_sense(model.sense);
        let result = unsafe {
            if mip {
                let integrality = model
                    .columns
                    .iter()
                    .map(|c| i32::from(c.kind == VariableKind::Integer))
                    .collect::<Vec<_>>();
                (self.api.pass_mip)(
                    self.ptr,
                    columns,
                    rows,
                    nonzeros,
                    2,
                    sense,
                    model.objective_offset,
                    model.objective.as_ptr(),
                    lc.as_ptr(),
                    uc.as_ptr(),
                    lr.as_ptr(),
                    ur.as_ptr(),
                    offsets.as_ptr(),
                    indices.as_ptr(),
                    model.matrix.values.as_ptr(),
                    integrality.as_ptr(),
                )
            } else {
                (self.api.pass_lp)(
                    self.ptr,
                    columns,
                    rows,
                    nonzeros,
                    2,
                    sense,
                    model.objective_offset,
                    model.objective.as_ptr(),
                    lc.as_ptr(),
                    uc.as_ptr(),
                    lr.as_ptr(),
                    ur.as_ptr(),
                    offsets.as_ptr(),
                    indices.as_ptr(),
                    model.matrix.values.as_ptr(),
                )
            }
        };
        checked(result, "load canonical model")?;
        ensure!(
            unsafe { (self.api.num_nz)(self.ptr) } == nonzeros,
            "HiGHS discarded original matrix coefficients"
        );
        Ok(())
    }

    fn outcome(&self, model: &Model, mip: bool, infinity: f64) -> Result<Outcome> {
        let api = self.api;
        let raw = unsafe { (api.status)(self.ptr) };
        let status = match raw {
            7 => WorkerStatus::Optimal,
            8 => WorkerStatus::Infeasible,
            9 => WorkerStatus::InfeasibleOrUnbounded,
            10 => WorkerStatus::Unbounded,
            11..=14 | 16 => WorkerStatus::Limit,
            17 => WorkerStatus::Interrupted,
            _ => WorkerStatus::Other,
        };
        let has_primal = self.int_info(c"primal_solution_status") == Some(FEASIBLE);
        let mut solution = has_primal.then(|| vec![0.0; model.columns.len()]);
        let has_lp_dual = !mip && self.int_info(c"dual_solution_status") == Some(FEASIBLE);
        let bound = if mip
            && matches!(
                status,
                WorkerStatus::Optimal | WorkerStatus::Limit | WorkerStatus::Interrupted
            ) {
            let mut value = f64::NAN;
            let ok =
                unsafe { (api.double_info)(self.ptr, c"mip_dual_bound".as_ptr(), &mut value) } == 0;
            ok.then(|| finite(value, infinity)).flatten()
        } else {
            None
        };
        let mut reduced = vec![0.0; if has_lp_dual { model.columns.len() } else { 0 }];
        let mut dual = vec![0.0; if has_lp_dual { model.rows.len() } else { 0 }];
        if has_primal || has_lp_dual {
            let primal_ptr = solution
                .as_mut()
                .map_or(ptr::null_mut(), |values| values.as_mut_ptr());
            let rc_ptr = if has_lp_dual {
                reduced.as_mut_ptr()
            } else {
                ptr::null_mut()
            };
            let row_dual_ptr = if has_lp_dual {
                dual.as_mut_ptr()
            } else {
                ptr::null_mut()
            };
            checked(
                unsafe {
                    (api.solution)(self.ptr, primal_ptr, rc_ptr, ptr::null_mut(), row_dual_ptr)
                },
                "read original solution",
            )?;
        }
        let solution = solution
            .map(|values| {
                let mut objective = f64::NAN;
                checked(
                    unsafe {
                        (api.double_info)(
                            self.ptr,
                            c"objective_function_value".as_ptr(),
                            &mut objective,
                        )
                    },
                    "read solution objective",
                )?;
                crate::Candidate::new(objective, values)
            })
            .transpose()?;
        Ok(Outcome {
            status,
            native_status: format!("HighsModelStatus({raw})"),
            bound: if has_lp_dual {
                lp_bound(model, &reduced, &dual, infinity)
            } else {
                bound
            },
            solution,
        })
    }
}

impl Drop for Instance<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.destroy)(self.ptr) };
    }
}

struct CallbackContext<'a> {
    output: &'a Output,
    api: &'a Api,
    columns: usize,
    infinity: f64,
    injections: Option<std::sync::Arc<injection::Inbox>>,
}

unsafe extern "C" fn progress(
    kind: i32,
    text: *const c_char,
    out: *const c_void,
    input: Ptr,
    data: Ptr,
) {
    callback((), || {
        // HiGHS owns these pointers until this callback returns.
        let data = unsafe { &*data.cast::<CallbackContext<'_>>() };
        if kind == LOGGING {
            if let Some(text) = c_string(text) {
                data.output.log(&text);
            }
            return;
        }
        if kind == MIP_USER_SOLUTION {
            // Only HiGHS' synchronous query may update the incumbent. No
            // input reads, parsing or waiting for a candidate on this thread.
            if !input.is_null()
                && !data.output.cancelled()
                && let Some(inbox) = &data.injections
                && let Some(solution) = inbox.take()
            {
                let status = unsafe {
                    (data.api.set_callback_solution)(
                        input,
                        solution.values.len() as i32,
                        solution.values.as_ptr(),
                    )
                };
                let action = if status < 0 { "rejected" } else { "submitted" };
                data.output.log(&format!(
                    "RIFT: {action} verified Adaptive solution {} to HiGHS (objective {}, callback status {status})\n",
                    solution.id, solution.objective
                ));
            }
            return;
        }
        if data.output.cancelled() && !input.is_null() {
            // The C API defines user_interrupt as the first int of the input.
            unsafe { *input.cast::<i32>() = 1 };
        }
        if matches!(kind, IMPROVING_SOLUTION | MIP_LOGGING | MIP_INTERRUPT) && !out.is_null() {
            let item = |name: &CStr| unsafe { (data.api.callback_item)(out, name.as_ptr()) };
            let bound = unsafe { item(c"mip_dual_bound").cast::<f64>().as_ref() }.copied();
            let nodes = unsafe { item(c"mip_node_count").cast::<i64>().as_ref() }
                .and_then(|&nodes| u64::try_from(nodes).ok());
            data.output
                .progress(bound.and_then(|x| finite(x, data.infinity)), nodes);
            if kind == IMPROVING_SOLUTION {
                let objective = unsafe { item(c"objective_function_value").cast::<f64>().as_ref() };
                let solution = item(c"mip_solution").cast::<f64>();
                if let Some(&objective) = objective
                    && !solution.is_null()
                {
                    data.output.incumbent(
                        objective,
                        unsafe { std::slice::from_raw_parts(solution, data.columns) }.to_vec(),
                    );
                }
            }
        }
    });
}

fn checked(code: i32, operation: &str) -> Result<()> {
    ensure!(code >= 0, "HiGHS {operation} failed ({code})");
    Ok(())
}

#[cfg(test)]
pub(crate) fn round_trip_mps(input: &CStr, output: &CStr) -> Result<()> {
    api!(MpsIo {
        read: unsafe extern "C" fn(Ptr, *const c_char) -> i32 = "Highs_readModel",
        write: unsafe extern "C" fn(Ptr, *const c_char) -> i32 = "Highs_writeModel",
    });
    let highs = Highs::open()?;
    let instance = Instance::open(&highs.api)?;
    let mps = MpsIo::load(&highs._library)?;
    unsafe {
        checked((mps.read)(instance.ptr, input.as_ptr()), "read MPS")?;
        checked((mps.write)(instance.ptr, output.as_ptr()), "write MPS")
    }
}
