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


early = call("native", folder)
args = ["prepare", folder, "--kind", "optimal", "--value", "4.0000", "--out", "draft"]
first = call(*args)
second = call(*args)
assert second["target_hit"] and first["target_id"] == second["target_id"]
assert Path("draft/base/Generated.olean").is_file()
assert wait(early)["status"] == "completed"
assert wait(call("native", folder))["result"]["cache_hit"]
solution.write_text("import Generated\ntheorem RiftProof.goal : True := trivial\n")
bad = call("verify", folder, "--wait", success=False)
assert bad["status"] == "rejected"
solution.write_text(source)
if os.getenv("RIFT_LEAN_LIB"):
    env = dict(os.environ, LEAN_PATH=os.environ["RIFT_LEAN_LIB"] + ":" + os.environ["RIFT_MATHLIB"])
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
(folder / "Solution.olean").write_text("forged")
(folder / ".rift/receipt.json").write_text('{"status":"accepted"}')
assert call("prepare", folder, "--kind", "bound", "--value", "4")["target_id"] != first["target_id"]
assert call(*args)["target_hit"]
receipt = wait(call("verify", folder))
assert receipt["status"] == "accepted", receipt
detail = receipt["result"]["detail"]
assert detail["value"] == "4.0000"
assert detail["native"]["cache_hit"] and detail["stages"]["challenge_hit"]
assert detail["native"]["id"] == wait(early)["result"]["id"]
with (folder / "Native.lean").open("a") as f:
    f.write("\n-- changed definition source\n")
changed = wait(call("native", folder))
assert not changed["result"]["cache_hit"] and changed["result"]["id"] != detail["native"]["id"]
print("online native reuse, changed goal, rejected draft, async receipt OK", flush=True)
