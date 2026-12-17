"""A single Adaptive workspace and real Controller, with no credentials or network."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

here = Path(__file__).resolve().parents[1]
exe = os.environ["RIFT_PROOF_CLIENT"]
folder = Path("myproof")
shutil.copytree(here / "examples/first", folder)
solution = folder / "Solution.lean"
source = solution.read_text()
solution.unlink()


def call(*args, success=True):
    p = subprocess.run([exe, "proof", *args], capture_output=True, text=True, timeout=240)
    assert (p.returncode == 0) == success, (args, p.stdout, p.stderr)
    return json.loads(p.stdout)


def wait(task):
    assert task["status"] == "pending"
    for _ in range(600):
        p = call("status", task["id"])
        if p["status"] != "pending":
            return p
        time.sleep(.35)
    raise TimeoutError(task)


goal = Path(os.environ["RIFT_GOAL"])
instance = Path(os.environ["RIFT_INSTANCE"])
assert instance.with_suffix(".olean").is_file() and not goal.exists()
early = call("native", folder)
solution.write_text("import Goal\ntheorem solution : True := trivial\n")
assert subprocess.run([exe, "proof", "verify", folder]).returncode != 0

def report(*args):
    return json.loads(subprocess.check_output([exe, "report", *args]))

def status():
    return json.loads(subprocess.check_output([exe, "status", "--json"]))

Path("first.sol").write_text("=obj= 4\nX 2\nY 1\n")
assert report("solution", "first.sol")["accepted"]
assert report("bound", "--value", "3.999999999999999999")["accepted"]
assert not status().get("proof_target") and not goal.exists()
assert report("bound", "--value", "4.0000")["accepted"]
target = status()["proof_target"]
assert target["kind"]["bound"]["decimal"] == "4"
assert report("bound", "--value", "4")["accepted"]
assert status()["proof_target"] == target and not status()["effective"]["dual"]
for _ in range(600):
    if goal.is_file():
        break
    time.sleep(.2)
assert "m.bound (4 : Rat)" in goal.read_text()
assert wait(early)["status"] == "completed"
assert wait(call("native", folder))["result"]["cache_hit"]
(folder / "Solution.olean").write_text("forged")
(folder / ".rift").mkdir(exist_ok=True)
(folder / ".rift/receipt.json").write_text('{"status":"accepted"}')
bad = call("verify", folder, "--wait", success=False)
assert bad["status"] == "rejected"
assert status()["proof_target"] == target and not status()["effective"]["dual"]
source = source.split("  · refine ⟨fun j")[0].replace("rfl, ?_, ?_⟩", "rfl, ?_⟩")
if os.getenv("RIFT_HIGHS_BROKER"):
    def bound(offset):
        request = Path("request.json")
        request.write_text(json.dumps(dict(backend="highs", model=dict(
            cols=[[False, 0., 1., 1.]], rows=[], offset=offset, maximize=False))))
        reply = json.loads(subprocess.check_output([exe, "broker", "solve", request]))
        return reply["result"]["fact_refs"][0]

    first, second = bound(1.), bound(2.)
    source = source.replace("open Rift", f'rift_fact "{second}"\nopen Rift').replace("intro ok", "intro ok _")
solution.write_text(source)
if os.getenv("RIFT_LEAN_LIB"):
    env = dict(os.environ, LEAN_PATH=":".join([str(goal.parent), str(instance.parent),
                                              os.environ["RIFT_LEAN_LIB"], os.environ["RIFT_MATHLIB"]]))
    scratch = Path("Test.lean")
    scratch.write_text("""
#check Finset.sum_comm
#check Finset.sum_le_sum
example (x : ℝ) : (x+1)^2 = x^2+2*x+1 := by ring
example (x : ℝ) (h : 2 ≤ x) : 1 ≤ x := by linarith
example (x : ℝ) : 0 ≤ x^2 := by positivity
example (x : ℝ) (h : x ≠ 0) : x / x = 1 := by field_simp
example : (3 : ℝ) < 5 := by norm_num
""")
    if os.getenv("RIFT_HIGHS_BROKER"):
        solution.write_text(f'import Goal\nrift_fact "{first}"\n#check aux0\n')
        subprocess.run(["python3", "-I", here / "editor.py", solution], env=env, check=True)
        old = json.loads((folder / ".rift/goal.json").read_text())
        solution.write_text(source)
    for path in (scratch, solution, solution):
        subprocess.run(["python3", "-I", here / "editor.py", path], env=env, check=True, timeout=140)
        if path == solution:
            with path.open("a") as f:
                f.write("\nexample : True := by trivial\n")
    cursor = folder / ".rift/cursor"
    if cursor.is_file():
        slot = json.loads(cursor.read_text())[1]
        (cursor.parent / (slot + ".deps")).unlink()
        subprocess.run(["python3", "-I", here / "editor.py", solution], env=env, check=True, timeout=140)
    print("editor cursor", cursor.is_file(), flush=True)
    marker = folder / ".rift/goal.json"
    current = json.loads(marker.read_bytes())
    if os.getenv("RIFT_HIGHS_BROKER"):
        assert old["base"] != current["base"] and current["facts"] == [second]
    marker.write_text(json.dumps(dict(current, target=-1)))
    assert subprocess.run([exe, "proof", "verify", folder]).returncode != 0
    marker.write_text(json.dumps(current))
receipt = wait(call("verify", folder))
assert receipt["status"] == "accepted", receipt
detail = receipt["result"]["detail"]
assert detail["value"] == "4"
if os.getenv("RIFT_HIGHS_BROKER"):
    assert detail["path"] == "solver" and detail["facts"][0]["fact_id"] == second
    assert detail["facts"][0]["cache_hit"] and detail["stages"]["target_hit"]
assert detail["native"]["cache_hit"] and detail["stages"]["challenge_hit"]
assert detail["native"]["id"] == wait(early)["result"]["id"]
with (folder / "Native.lean").open("a") as f:
    f.write("\n-- changed definition source\n")
changed = wait(call("native", folder))
assert not changed["result"]["cache_hit"] and changed["result"]["id"] != detail["native"]["id"]
print("online native reuse, unique closing goal, rejected draft, async receipt OK", flush=True)
