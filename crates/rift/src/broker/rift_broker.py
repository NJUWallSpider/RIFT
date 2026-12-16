"""Run-local adapter for the pinned OR-Tools Python distribution.

This is a client, never an authority. The host independently parses the
model, binds the solver and records any admissible facts. Native callbacks
and models outside the supported subset keep the original OR-Tools API.
"""

import os
import sys


def cp_model(task_id):
    """Retrieve data only. Pass the fresh CpModelProto to case.infeasible."""
    import json
    import subprocess

    from google.protobuf import text_format
    from ortools.sat.cp_model_pb2 import CpModelProto

    if not isinstance(task_id, str) or not task_id or task_id.startswith("-"):
        raise ValueError("expected a broker task ID")
    exe = os.environ.get("VERIFT_RIFT_CLIENT") or os.environ.get("RIFT_CP_BROKER")
    if not exe:
        raise RuntimeError("no active RIFT broker")
    request = json.loads(subprocess.check_output([exe, "broker", "model", task_id, "--full"]))
    if request.get("backend") != "cp-sat" or request.get("format") not in (
        "rift-cp-search-v1", "rift-solver-v1"
    ):
        raise ValueError("expected a CP-SAT feasibility task")
    return text_format.Parse(request["model"], CpModelProto())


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


def _search(solver, request, cp):
    import json
    import subprocess
    import tempfile

    from google.protobuf import text_format
    from ortools.sat.cp_model_pb2 import CpSolverResponse

    with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".json") as body:
        json.dump(request, body, allow_nan=False, separators=(",", ":"))
        body.flush()
        cmd = [os.environ["RIFT_CP_BROKER"], "broker", "solve", body.name]
        with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            sub = _Subscription(proc)
            with solver._CpSolver__lock:
                solver._CpSolver__solve_wrapper = sub
            try:
                out, _ = proc.communicate()
            except BaseException:
                sub.stop_search()
                raise
            finally:
                with solver._CpSolver__lock:
                    solver._CpSolver__solve_wrapper = None
            if sub.stopped:
                return cp.cmh.CpSolverResponse()
            if proc.returncode:
                raise RuntimeError("broker unavailable")
    reply = json.loads(out)
    solver.rift_task_id = reply.get("task_id")
    status = reply.get("solver_status")
    facts = tuple(reply.get("fact_refs", ()))
    response = cp.cmh.CpSolverResponse()
    log = ""
    if "response_hex" in reply:
        pb = CpSolverResponse.FromString(bytes.fromhex(reply["response_hex"]))
        log = pb.solve_log
        if not solver.parameters.log_to_response:
            pb.ClearField("solve_log")
        if not response.parse_text_format(text_format.MessageToString(pb)):
            raise RuntimeError("invalid native response")
    elif status == "INFEASIBLE" and reply["status"] == "resolved" and facts:
        # A cached negative result carries no new search statistics.
        response.status = cp.INFEASIBLE
    else:
        raise RuntimeError("broker did not solve this request " + reply.get("status", ""))
    if response.status.name != status:
        raise RuntimeError("mismatched CP-SAT response")
    if response.status == cp.INFEASIBLE and reply["status"] == "resolved":
        solver.rift_fact_ids = facts
    if log and solver.parameters.log_to_stdout:
        print(log, end="", flush=True)
    return response


def _patch(cp):
    from google.protobuf.message import DecodeError
    from google.protobuf.text_format import ParseError

    if getattr(cp.CpSolver.solve, "_rift", False):
        return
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
        self.rift_task_id = None
        self.rift_fact_ids = ()
        self.rift_fallback_reason = None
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


def install():
    """Delay importing OR-Tools, protobuf and pandas until the agent uses CP-SAT."""
    if not os.environ.get("RIFT_CP_BROKER"):
        return
    name = "ortools.sat.python.cp_model"
    if name in sys.modules:
        _patch(sys.modules[name])
        return
    if any(getattr(item, "_rift_target", None) == name for item in sys.meta_path):
        return

    class Finder:
        _rift_target = name

        def find_spec(self, fullname, path, target=None):
            if fullname != name:
                return None
            from importlib.machinery import PathFinder

            spec = PathFinder.find_spec(fullname, path)
            if spec is not None:
                load = spec.loader.exec_module

                def execute(module):
                    load(module)
                    _patch(module)

                spec.loader.exec_module = execute
            return spec

    sys.meta_path.insert(0, Finder())
