"""Run-local adapter for the pinned OR-Tools Python distribution.

This is a client, never an authority. The host independently parses the
model, binds the solver and records any admissible facts. Native callbacks
and models outside the supported subset keep the original OR-Tools API.
"""

import os
import sys


def cp_model(task_id):
    """Retrieve data only. Returns a fresh CpModelProto."""
    import json
    import subprocess

    from google.protobuf import json_format, text_format
    from ortools.sat.cp_model_pb2 import CpModelProto

    if not isinstance(task_id, str) or not task_id or task_id.startswith("-"):
        raise ValueError("expected a broker task ID")
    exe = os.environ.get("RIFT_CP_BROKER")
    if not exe:
        raise RuntimeError("no active RIFT broker")
    request = json.loads(subprocess.check_output([exe, "broker", "model", task_id, "--full"]))
    if request.get("backend") != "cp-sat" or request.get("format") not in (
        None, "rift-cp-search-v1", "rift-solver-v1"
    ):
        raise ValueError("expected a CP-SAT feasibility task")
    parse = text_format.Parse if isinstance(request["model"], str) else json_format.ParseDict
    return parse(request["model"], CpModelProto())


def _request(solver, model, callback):
    import math

    from google.protobuf import text_format
    from ortools.sat import cp_model_pb2, sat_parameters_pb2

    if callback is not None or solver.log_callback is not None or solver.best_bound_callback is not None:
        raise ValueError("native callbacks require local search")
    params = text_format.Parse(str(solver.parameters), sat_parameters_pb2.SatParameters())
    settings = {field.name: value for field, value in params.ListFields()}
    workers = settings.pop("num_workers", 0)
    legacy = settings.pop("num_search_workers", 0)
    if workers and legacy or min(workers, legacy) < 0:
        raise ValueError("invalid worker settings")
    seconds = settings.pop("max_time_in_seconds", 1500)
    if not math.isfinite(seconds) or not 1e-9 <= seconds <= 1500:
        raise ValueError("unsupported time limit")
    # Delivery belongs to this caller. Worker stdout is reserved for IPC.
    settings.pop("log_to_stdout", None)
    settings.pop("log_to_response", None)
    supported = {"random_seed", "log_search_progress", "log_subsolver_statistics",
                 "stop_after_first_solution", "cp_model_presolve",
                 "use_try_edge_reasoning_in_no_overlap_2d", "use_timetabling_in_no_overlap_2d",
                 "use_area_energetic_reasoning_in_no_overlap_2d",
                 "use_energetic_reasoning_in_no_overlap_2d", "randomize_search"}
    if settings.keys() - supported:
        raise ValueError("unsupported search settings " + ", ".join(sorted(settings.keys() - supported)))
    settings["time_ns"] = int(seconds * 1_000_000_000)
    proto = text_format.Parse(str(model.proto), cp_model_pb2.CpModelProto())
    if proto.HasField("objective") and (
        proto.objective.scaling_factor not in (0, 1, -1)
        or any(f.name != "scaling_factor" for f, _ in proto.objective.ListFields())
    ):
        raise ValueError("only zero-objective feasibility models are brokered")
    if any(field.name not in ("name", "variables", "constraints", "objective")
           for field, _ in proto.ListFields()):
        raise ValueError("only unconditioned feasibility models are brokered")
    supported = {"linear", "interval", "no_overlap", "no_overlap_2d", "cumulative",
                 "all_diff", "bool_or", "bool_and", "at_most_one", "exactly_one"}
    for row in proto.constraints:
        kind = row.WhichOneof("constraint")
        if kind not in supported:
            raise ValueError(f"unsupported constraint {kind}")
    # Invalid native inputs (including bad references) must still return
    # MODEL_INVALID through the original implementation.
    if model.validate():
        raise ValueError("invalid CP-SAT model")
    return {"format": "rift-cp-search-v1", "backend": "cp-sat",
            "model": text_format.MessageToString(proto), "workers": workers or legacy,
            "search": settings}


class _Subscription:
    """stop_search detaches this subscriber without killing a shared worker."""

    def __init__(self, proc):
        self.proc = proc
        self.stopped = False

    def stop_search(self):
        self.stopped = True
        self.proc.terminate()


def _send(exe, request, solver=None):
    import json
    import subprocess
    import tempfile

    with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".json") as body:
        json.dump(request, body, sort_keys=True, allow_nan=False, separators=(",", ":"))
        body.flush()
        cmd = [exe, "broker", "solve", body.name]
        if solver is None:
            try:
                return json.loads(subprocess.check_output(cmd, stderr=subprocess.PIPE))
            except subprocess.CalledProcessError as exc:
                raise RuntimeError(exc.stderr.decode(errors="replace")[:500]) from exc
        with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            sub = _Subscription(proc)
            with solver._CpSolver__lock:
                solver._CpSolver__solve_wrapper = sub
            try:
                out, error = proc.communicate()
            except BaseException:
                sub.stop_search()
                raise
            finally:
                with solver._CpSolver__lock:
                    solver._CpSolver__solve_wrapper = None
            if sub.stopped:
                return None
            if proc.returncode:
                raise RuntimeError(error.decode(errors="replace")[:500] or "broker unavailable")
    return json.loads(out)


def _clear(solver):
    solver.rift_cache_hit = False
    solver.rift_task_id = None
    solver.rift_fact_ids = ()
    solver.rift_fallback_reason = None


def _record(solver, reply):
    solver.rift_task_id = reply["task_id"]
    solver.rift_cache_hit = reply["cache_hit"]
    solver.rift_fact_ids = tuple(reply["result"]["fact_refs"])


def _search(solver, request, cp):
    reply = _send(os.environ["RIFT_CP_BROKER"], request, solver)
    if reply is None:
        return cp.cmh.CpSolverResponse()
    response = cp.cmh.CpSolverResponse()
    if not response.parse_text_format(reply["result"]["response"]):
        raise RuntimeError("invalid CP-SAT response")
    _record(solver, reply)
    if response.solve_log and solver.parameters.log_to_stdout:
        print(response.solve_log, end="", flush=True)
    if not solver.parameters.log_to_response:
        response.solve_log = ""
    return response


def _patch(cp):
    from google.protobuf.message import DecodeError
    from google.protobuf.text_format import ParseError

    if getattr(cp.CpSolver.solve, "_rift", False):
        return
    _clear(cp.CpSolver)
    original = cp.CpSolver.solve
    reported = set()

    def notice(message):
        # Keep model output machine-readable even during a large batch.
        if message in reported or len(reported) >= 16:
            return
        reported.add(message)
        try:
            print(f"RIFT CP-SAT: {message}", file=sys.stderr, flush=True)
        except (OSError, ValueError):
            pass

    def solve(self, model, solution_callback=None):
        _clear(self)
        try:
            request = _request(self, model, solution_callback)
            response = _search(self, request, cp)
        except (ValueError, OSError, RuntimeError, ParseError, DecodeError) as exc:
            self.rift_fallback_reason = str(exc)
            if os.environ.get("RIFT_CP_BROKER_STRICT") == "1":
                raise
            self.rift_task_id = None
            self.rift_fact_ids = ()
            notice(f"running locally without certified facts ({exc})")
            return original(self, model, solution_callback)
        if response.status == cp.UNKNOWN and request["search"].get(
            "use_area_energetic_reasoning_in_no_overlap_2d"
        ):
            notice("UNKNOWN with use_area_energetic_reasoning_in_no_overlap_2d enabled. "
                   "This optional search setting can slow some models. Try the default settings.")
        self._CpSolver__response = response
        return response.status

    solve._rift = True
    cp.CpSolver.solve = solve


def _highs_request(s, h):
    import math
    if s._rift_local or s.HandleKeyboardInterrupt or any(cb.callbacks for cb in s.callbacks):
        raise ValueError(s._rift_local or "callback or asynchronous search")
    if s.getHessianNumNz() or s.getNumLinearObjectives():
        raise ValueError("nonlinear or multiple objectives")
    options, defaults = s.getOptions(), h.HighsOptions()
    changed = {k: getattr(options, k) for k in dir(options)
               if not k.startswith("_") and getattr(options, k) != getattr(defaults, k)}
    threads = changed.pop("threads", 0)
    for key in ("log_to_console", "output_flag"):
        changed.pop(key, None)
    if changed.keys() - {"time_limit", "random_seed", "mip_abs_gap", "mip_rel_gap", "mip_max_nodes",
                         "presolve", "parallel", "mip_heuristic_effort", "mip_max_improving_sols",
                         "simplex_iteration_limit", "ipm_iteration_limit", "mip_detect_symmetry"}:
        raise ValueError("unsupported HiGHS options")
    if s.ensureRowwise() != h.HighsStatus.kOk:
        raise ValueError("could not read HiGHS row matrix")
    p = s.getLp()
    a = p.a_matrix_
    types = p.integrality_ or [h.HighsVarType.kContinuous] * p.num_col_
    if any(k not in (h.HighsVarType.kInteger, h.HighsVarType.kContinuous) for k in types):
        raise ValueError("unsupported integrality")

    def limit(v, lower):
        if v == (-math.inf if lower else math.inf):
            return None
        if not math.isfinite(v):
            raise ValueError("invalid bound")
        return float(v)

    cols = [[kind == h.HighsVarType.kInteger, limit(lo, True), limit(hi, False), float(c)]
            for kind, lo, hi, c in zip(types, p.col_lower_, p.col_upper_, p.col_cost_)]
    starts, indices, values = a.start_, a.index_, a.value_
    rows = [[limit(lo, True), limit(hi, False), [[int(indices[j]), float(values[j])]
                                   for j in range(starts[i], starts[i + 1])]]
            for i, (lo, hi) in enumerate(zip(p.row_lower_, p.row_upper_))]
    return dict(backend="highs", workers=threads, search=changed,
                model=dict(cols=cols, rows=rows, offset=p.offset_, maximize=p.sense_ == h.ObjSense.kMaximize))


def _patch_highs(h):
    # highspy 1.16 uses super().run() and super().getSolution() internally.
    # Intercept those bindings, preserving the public Highs class and helpers.
    base = h.Highs.__base__
    original = base.run
    if getattr(original, "_rift", False):
        return
    _clear(h.Highs)
    h.Highs._rift_local = None
    h.Highs._rift_response = None

    def run(self):
        if not isinstance(self, h.Highs):
            return original(self)
        _clear(self)
        self._rift_response = None
        try:
            request = _highs_request(self, h)
            answer = _send(os.environ["RIFT_HIGHS_BROKER"], request)
            data = answer["result"]
            info, sol = h.HighsInfo(), h.HighsSolution()
            for key, value in data["info"].items():
                setattr(info, key, float(value) if isinstance(value, str) else value)
            for key, value in data["solution"].items():
                setattr(sol, key, value)
            self._rift_response = dict(getInfo=info, getSolution=sol,
                                       getModelStatus=h.HighsModelStatus(data["model_status"]),
                                       getObjectiveValue=info.objective_function_value,
                                       getRunTime=data["runtime"])
            _record(self, answer)
            return h.HighsStatus(data["run_status"])
        except (ValueError, OSError, RuntimeError, TypeError, AttributeError, KeyError) as exc:
            if os.environ.get("RIFT_HIGHS_BROKER_STRICT") == "1":
                raise
            self.rift_fallback_reason = str(exc)
            return original(self)

    run._rift = True
    base.run = run

    def getter(name):
        local = getattr(base, name)

        def get(self, *args):
            data = getattr(self, "_rift_response", None)
            if data is None:
                return local(self, *args)
            if name == "getInfoValue":
                if args and hasattr(data["getInfo"], args[0]):
                    return h.HighsStatus.kOk, getattr(data["getInfo"], args[0])
                return local(self, *args)
            return data[name]
        return get

    for key in ("getInfo", "getInfoValue", "getSolution", "getModelStatus", "getObjectiveValue", "getRunTime"):
        setattr(base, key, getter(key))

    def invalidate(cls, name):
        local = getattr(cls, name)

        def call(self, *args, **kwargs):
            if isinstance(self, h.Highs):
                self._rift_response = None
                _clear(self)
                if name in ("clear", "clearSolver", "clearModel"):
                    self._rift_local = None
                if name in ("setBasis", "setSolution", "readBasis", "readSolution",
                            "startCallback", "startCallbackInt", "startSolve", "postsolve", "crossover"):
                    self._rift_local = name
                if name == "setCallback" and (not args or args[0] != h.Highs._Highs__internal_callback):
                    self._rift_local = name
            return local(self, *args, **kwargs)
        setattr(cls, name, call)

    for name in dir(base):
        if name.startswith(("add", "change", "clear", "delete", "pass", "read", "startCallback")) or name in (
                "setBasis", "setSolution", "setCallback", "postsolve", "crossover", "feasibilityRelaxation"):
            invalidate(base, name)
    invalidate(h.Highs, "startSolve")


def install():
    from importlib.machinery import PathFinder
    hooks = {}
    if os.environ.get("RIFT_CP_BROKER"):
        hooks["ortools.sat.python.cp_model"] = _patch
    if os.environ.get("RIFT_HIGHS_BROKER"):
        hooks["highspy"] = _patch_highs
    for name in list(hooks):
        if name in sys.modules:
            hooks.pop(name)(sys.modules[name])

    class Finder:
        def find_spec(self, fullname, path, target=None):
            if fullname not in hooks:
                return None
            spec = PathFinder.find_spec(fullname, path)
            if spec is not None:
                load = spec.loader.exec_module

                def execute(module):
                    load(module)
                    hooks[fullname](module)

                spec.loader.exec_module = execute
            return spec

    if hooks:
        sys.meta_path.insert(0, Finder())
