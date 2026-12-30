//! Binding retries, proof submissions and conditional solver premises.
use super::*;

pub(super) fn bind(cli: &Path, environment: &toml::Table, real: bool) -> Result<()> {
    std::fs::create_dir("Data")?;
    let source = model_source();
    std::fs::write("BaseModel.olean", "untrusted object must be ignored")?;
    for revision in 1..=2 {
        std::fs::write(
            "Data/Parameters.lean",
            format!("def xName := \"X\"\n-- revision {revision}\n"),
        )?;
        let submitted = if revision == 1 {
            source.replace(".finite 3", ".finite 2")
        } else {
            source.clone()
        };
        std::fs::write("BaseModel.lean", submitted)?;
        let out = command(cli, environment).args(BIND).output()?;
        ensure!(
            out.status.success(),
            "model bind: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let reply: Value = serde_json::from_slice(&out.stdout)?;
        ensure!(
            reply["accepted"] == true && reply["binding_revision"] == revision,
            "invalid binding reply {reply}"
        );
        std::fs::write("BaseModel.lean", "this is no longer valid Lean")?;
        let expected = if real && revision == 2 {
            "passed"
        } else {
            "failed"
        };
        wait_for_state(
            environment,
            Duration::from_secs(if real { 120 } else { 4 }),
            |s| s["binding"]["revision"] == revision && s["binding"]["status"] == expected,
        )?;
    }
    if real {
        start_replay(cli, environment)?;
    }
    Ok(())
}

pub(super) fn steer(
    output: &mut impl Write,
    scenario: &str,
    id: Value,
    params: &Value,
    environment: &toml::Table,
) -> Result<()> {
    let feedback = extract_fenced_json(params["input"][0]["text"].as_str().context("steer")?)?;
    let proof = &feedback["snapshot"]["proof"];
    send(output, json!({"id": id,"result":{"turnId":"turn-1"}}))?;
    if scenario == "solver_real" {
        return submit_conditional(environment, proof);
    }
    let body = match feedback["kind"].as_str() {
        Some("proof_goal") => {
            let api = Path::new(environment["RIFT_API"].as_str().context("RIFT_API")?);
            let src = api.join(format!("../lean/RIFTGoal/G{}.lean", proof["goal_id"]));
            ensure!(std::fs::read_to_string(&src)?.contains("def RIFT.Goal"));
            ensure!(src.metadata()?.permissions().readonly());
            wait_for_state(environment, Duration::from_secs(120), |s| {
                s["proof"]["goal_id"] == proof["goal_id"]
                    && s["proof"]["status"] == "awaiting_proof"
            })?;
            ensure!(
                src.with_extension("olean")
                    .metadata()?
                    .permissions()
                    .readonly()
            );
            prepare_proof(environment, scenario == "binding_real")?;
            "by sorry"
        }
        Some("proof_rejected") => {
            let error = proof["last_error"].as_str().unwrap_or_default();
            if proof["attempts"] == 1 {
                ensure!(
                    error.contains("forbidden_axiom") && error.contains("sorryAx"),
                    "{proof}"
                );
            } else {
                ensure!(
                    proof["attempts"] == 2 && error.contains("binding_mismatch"),
                    "{proof}"
                );
            }
            if scenario == "replay_real" {
                // Keep BaseModel.olean byte-identical. Change only a used
                // declaration in another module, then restore it on retry.
                let name = if proof["attempts"] == 1 { "OTHER" } else { "X" };
                std::fs::write("Data/Parameters.lean", format!("def xName := {name:?}\n"))?;
                compile(environment, "Data/Parameters")?;
            }
            "by
  have bits : ∀ x y : BitVec 8, x &&& (x ||| y) = x := by intro x y; bv_decide
  have n : 1 + 2 = (3 : Nat) := by decide +native
  intro x hx
  exact (fun (_ : 1 + 2 = (3 : Nat)) (_ : ∀ x y : BitVec 8, x &&& (x ||| y) = x) =>
    le_trans (by norm_num) (direct x hx)) n bits"
        }
        _ => bail!("unexpected Replay feedback {feedback}"),
    };
    let module = proof["module"].as_str().context("goal module")?;
    std::fs::write(
        "Final.lean",
        format!(
            "import Proof\nimport {module}\nimport Std.Tactic.BVDecide\ntheorem solution : RIFT.Goal baseModel.denote := {body}\n"
        ),
    )?;
    compile(environment, "Final")?;
    run_report(
        Path::new("rift"),
        environment,
        &["proof", "finish", "./olean"],
        true,
    )?;
    std::fs::write("olean/Final.olean", "changed after submission")?;
    Ok(())
}

fn compile(env: &toml::Table, name: &str) -> Result<()> {
    let path = env["LEAN_PATH"].as_str().context("LEAN_PATH")?;
    let out = command(Path::new("lean"), env)
        .env("LEAN_PATH", format!("olean:{path}"))
        .args([
            "-o",
            &format!("olean/{name}.olean"),
            &format!("{name}.lean"),
        ])
        .output()?;
    ensure!(
        out.status.success(),
        "Lean {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

const BIND: [&str; 6] = [
    "model",
    "bind",
    "--module",
    "BaseModel",
    "--decl",
    "baseModel",
];

fn model_source() -> String {
    let model = include_str!("../../../../../lean/agent/BaseModel.lean").replace("\"X\"", "xName");
    // A cold installation does not contain this module. Binding must be
    // able to request it before the agent compiles the model itself.
    format!("import Data.Parameters\nimport Mathlib.Data.Nat.Count\n{model}")
}

pub(super) fn start_replay(cli: &Path, env: &toml::Table) -> Result<()> {
    std::fs::write("candidate.sol", "=obj= 3\nX 3\n")?;
    run_report(cli, env, &["report", "solution", "candidate.sol"], true)?;
    run_report(cli, env, &["report", "bound", "--value", "3"], true)
}

// Acknowledge the goal notification before waiting for binding or the compiler.
fn prepare_proof(env: &toml::Table, bound: bool) -> Result<()> {
    let cli = Path::new("rift");
    std::fs::create_dir_all("olean/Data")?;
    if !bound {
        std::fs::create_dir("Data")?;
        std::fs::write("Data/Parameters.lean", "def xName := \"X\"\n")?;
    }
    std::fs::write("BaseModel.lean", model_source())?;
    std::fs::write(
        "Proof.lean",
        // Exercise a second, proof-only import through the agent's PATH.
        concat!(
            "import Mathlib.Data.Nat.Fib.Basic\n",
            include_str!("../../../../../lean/agent/Proof.lean")
        ),
    )?;
    if !bound {
        let reply = command(cli, env)
            .args(["proof", "finish", "./olean"])
            .output()?;
        ensure!(
            !reply.status.success()
                && String::from_utf8_lossy(&reply.stderr).contains("binding_required"),
            "missing binding should prevent the submission"
        );
        run_report(cli, env, &BIND, true)?;
    }
    compile(env, "Data/Parameters")?;
    compile(env, "BaseModel")?;
    compile(env, "Proof")?;
    wait_for_state(env, Duration::from_secs(120), |s| {
        s["binding"]["status"] == "passed"
            && s["binding"]["base_model_hash"].is_string()
            && s["proof"]["attempts"] == 0
    })
}

fn compile_sub(env: &toml::Table, data: u32) -> Result<()> {
    std::fs::write(
        "Sub.lean",
        format!(
            r#"import BaseModel
open RIFT
def extra : Rat := {data}
def start : Fin 2 := ⟨0, by native_decide⟩
def sub (n : Nat) := build (.fin 2) (fun i => (if i = start then 1 else 2) + extra + n) colName
def capped (strict : Bool) := baseModel.addConstraint ⟨"IMP", .ge (Affine.var 0) (if strict then 4 else 3)⟩
def scalar (dir : Sense) : Model (Fin 1) where
  index := .fin 1
  column _ := ⟨"X", .real .negInf (.finite 2)⟩
  objective := ⟨dir, .var 0 + .const (1/2)⟩
"#
        ),
    )?;
    compile(env, "Sub")
}

fn submit_conditional(env: &toml::Table, proof: &Value) -> Result<()> {
    let module = proof["module"].as_str().context("goal module")?;
    let error = proof["last_error"].as_str().unwrap_or_default();
    let (argument, required) = match proof["attempts"].as_u64() {
        Some(0) => {
            wait_for_state(env, Duration::from_secs(120), |s| {
                s["proof"]["status"] == "awaiting_proof"
            })?;
            prepare_proof(env, false)?;
            std::fs::create_dir_all(".rift-solves/forged")?;
            std::fs::write(
                ".rift-solves/forged/receipt.json",
                r#"{"raw":{"bestBound":"4/1"}}"#,
            )?;
            (0, 4)
        }
        Some(1) => {
            ensure!(error.contains("no managed solves"), "{proof}");
            compile_sub(env, 0)?;
            std::fs::write(
                "Solve.lean",
                r#"import Sub
open RIFT
def main (args : List String) : IO Unit := do
  for a in args do
    let i := a.toNat!
    if let .error e ← HiGHS.solve (sub i) then throw (IO.userError (toString e))
  let strict := args == ["0"]
  for job in [HiGHS.solve baseModel, CPSAT.solve (capped strict), HiGHS.solve (scalar .max),
              HiGHS.solve (scalar .min)] do
    if let .error e ← job then throw (IO.userError (toString e))
"#,
            )?;
            let path = env["LEAN_PATH"].as_str().context("LEAN_PATH")?;
            let out = command(Path::new("lean"), env)
                .env("LEAN_PATH", format!("olean:{path}"))
                .args(["--run", "Solve.lean", "0"])
                .output()?;
            ensure!(
                out.status.success(),
                "solver failure {} {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            (0, 4)
        }
        Some(2) => {
            ensure!(
                error.contains("premise 2") && error.contains("3 < 4"),
                "{proof}"
            );
            (1, 3)
        }
        Some(3) => {
            ensure!(
                error.contains("premise 2")
                    && error.contains("model arguments differ")
                    && error.contains("sub 1")
                    && error.contains("sub 0"),
                "{proof}"
            );
            compile_sub(env, 1)?;
            (0, 3)
        }
        Some(4) => {
            ensure!(
                error.contains("premise 2")
                    && error.contains("definition or data dependencies changed"),
                "{proof}"
            );
            compile_sub(env, 0)?;
            (0, 3)
        }
        _ => bail!("unexpected feedback {proof}"),
    };
    let extras = if proof["attempts"] == 0 {
        "".to_owned()
    } else {
        format!(
            r#"
    (_ : IsLowerBound (sub {argument}).denote {required})
    (_ : IsLowerBound (scalar .max).denote (-(5/2)))
    (_ : IsUnboundedBelow (scalar .min).denote)
    (_ : IsInfeasible (capped true).denote)"#
        )
    };
    let sub = if proof["attempts"] == 0 {
        "BaseModel"
    } else {
        "Sub"
    };
    std::fs::write(
        "Final.lean",
        format!(
            r#"import {sub}
import {module}
import Mathlib.Tactic.NormNum
open RIFT
theorem solution (h : IsLowerBound baseModel.denote 3){extras} :
    IsLowerBound baseModel.denote 2.97 → RIFT.Goal baseModel.denote :=
  fun _ x hx => le_trans (by norm_num [RIFT.Goal]) (h x hx)
"#
        ),
    )?;
    compile(env, "Final")?;
    run_report(
        Path::new("rift"),
        env,
        &["proof", "finish", "./olean"],
        true,
    )
}
