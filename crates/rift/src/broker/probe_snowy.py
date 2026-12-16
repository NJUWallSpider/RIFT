"""Opt-in regression on the original neos-4338804-snowy MPS, no archived code."""

import itertools
import json
import os
from pathlib import Path

JOBS = range(21)


def adaptive():
    import highspy
    from ortools.sat.python import cp_model as cp

    os.environ["RIFT_CP_BROKER_STRICT"] = "1"
    reader = highspy.Highs()
    reader.silent()
    assert reader.readModel("../../input/model.mps.gz") == highspy.HighsStatus.kOk
    reader.ensureRowwise()
    p = reader.getLp()
    assert (p.num_col_, p.num_row_) == (1344, 1701)
    w = [101 - int(p.col_upper_[1302 + i]) for i in JOBS]
    h = [101 - int(p.col_upper_[1323 + i]) for i in JOBS]
    d = [1 + int(p.row_lower_[i]) for i in JOBS]
    c = [int(p.col_cost_[21 + i]) for i in JOBS]
    assert sum(c[i] * d[i] for i in JOBS) == 1447

    def schedules(budget, starts=()):
        i = len(starts)
        if i == len(JOBS):
            yield 23 - budget, starts
        else:
            for t in range(1 + budget // c[i]):
                yield from schedules(budget - t * c[i], (*starts, t))

    def active(times, time):
        return [i for i in JOBS if times[i] <= time < times[i] + d[i]]

    def feasible_area(times):
        return all(sum(w[i] * h[i] for i in active(times, t)) <= 10000 for t in set(times))

    candidates = list(schedules(23))
    small = sorted((cost, t) for cost, t in candidates if feasible_area(t))
    assert (len(candidates), len(small)) == (928, 11)
    representatives = []
    records = []

    def solve(times, feasible):
        model = cp.CpModel()
        x = [model.new_int_var(0, 100 - w[i], f"0_{i}") for i in JOBS]
        y = [model.new_int_var(0, 100 - h[i], f"1_{i}") for i in JOBS]
        model.add(x[2] <= 26)
        model.add(y[2] <= 29)
        a = [model.new_fixed_size_interval_var(x[i], w[i], "") for i in JOBS]
        b = [model.new_fixed_size_interval_var(y[i], h[i], "") for i in JOBS]
        for t in sorted(set(times)):
            jobs = active(times, t)
            ax, ay = [a[i] for i in jobs], [b[i] for i in jobs]
            model.add_no_overlap_2d(ax, ay)
            model.add_cumulative(ax, [h[i] for i in jobs], 100)
            model.add_cumulative(ay, [w[i] for i in jobs], 100)
        solver = cp.CpSolver()
        params = solver.parameters
        params.num_workers = 4
        params.random_seed = 1
        params.stop_after_first_solution = True
        params.use_timetabling_in_no_overlap_2d = True
        params.use_energetic_reasoning_in_no_overlap_2d = True
        for seconds in (1, 10, 30):
            params.max_time_in_seconds = seconds
            result = solver.solve(model)
            assert solver.rift_task_id and solver.rift_fallback_reason is None
            if result != cp.UNKNOWN:
                break
            assert not solver.rift_fact_ids
        if not feasible:
            assert result == cp.INFEASIBLE and len(solver.rift_fact_ids) == 1
            records.append([solver.rift_task_id, solver.rift_fact_ids[0], seconds])
            return
        assert result in (cp.OPTIMAL, cp.FEASIBLE) and not solver.rift_fact_ids
        # Lift the placement back to all 1,344 original columns, check all rows.
        point = [1 + t for t in times] + [t + length for t, length in zip(times, d)]
        point.extend([0] * 1260)
        point.extend(1 + solver.value(v) for v in x + y)
        matrix = p.a_matrix_
        rows = [dict(zip(matrix.index_[lo:hi], matrix.value_[lo:hi]))
                for lo, hi in zip(matrix.start_, matrix.start_[1:])]

        def lhs(row):
            return sum(point[j] * value for j, value in row.items())

        for i in range(441, 1701):
            index = next(j for j, a in rows[i].items() if a == 10000)
            if lhs(rows[i]) + 10000 <= p.row_upper_[i]:
                point[index] = 1
        assert len(rows) == 1701 and len(point) == 1344
        assert all(lo <= val <= hi for lo, val, hi in zip(p.col_lower_, point, p.col_upper_))
        assert all(lo <= lhs(r) <= hi for lo, r, hi in zip(p.row_lower_, rows, p.row_upper_))
        assert sum(a * v for a, v in zip(p.col_cost_, point)) == 1471
        Path("1471.sol").write_text("=obj= 1471\n" + "".join(
            f"{name} {value}\n" for name, value in zip(p.col_names_, point)))

    for cost, starts in small:
        edges = {(i, j) for i, j in itertools.combinations(JOBS, 2)
                 if starts[i] < starts[j] + d[j] and starts[j] < starts[i] + d[i]}
        if not any(previous <= edges for previous in representatives):
            representatives.append(edges)
            solve(starts, False)
    assert len(representatives) == len(records) == 7
    solve([2 if i in (3, 18, 19) else 0 for i in JOBS], True)
    Path("snowy.json").write_text(json.dumps(records))


def proof():
    import rift_broker
    import verift as v

    tasks = json.loads(Path("../../adaptive/workspace/snowy.json").read_bytes())
    source = v.Model.from_mps(Path(os.environ["RIFT_SOURCE"]))
    case = v.Case.dual_bound(source, 1471)
    refs = [case.infeasible(rift_broker.cp_model(task), solver="cp-sat", name=f"rep{i}")
            for i, (task, _, _) in enumerate(tasks)]
    with v.Session(expected_inputs=v.ExpectedInputs(source), expected_claim=v.Claim.dual_bound(1471),
                   policy=v.TrustPolicy(solvers=[v.CpSatGlobal()])) as session:
        job = session.prepare(case)
        assert len(job.obligations) == 7
        r = session.prefetch(job, facts=refs, reuse="only").result()
        assert r.status == "resolved" and r.fact_hits == 7, r.summary()
        assert r.metrics.solver_run_us == 0 and "receipt_id" not in r
        assert list(r.fact_refs) == [fact for _, fact, _ in tasks]
        assert len(set(r.fact_refs)) == 7
        Path("reuse.json").write_text(json.dumps(dict(
            schedules=928, area_feasible=11, representatives=7, hit=r.fact_hits,
            solver_run_us=r.metrics.solver_run_us, budget_s=[s for _, _, s in tasks],
            feasible_objective=1471, fact_ids=list(r.fact_refs))))


if "RIFT_SOURCE" in os.environ:
    proof()
else:
    adaptive()
