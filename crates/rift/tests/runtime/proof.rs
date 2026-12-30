use super::*;

#[test]
fn reports_omit_evidence_and_only_proof_directories_can_be_submitted() {
    let fixture = Fixture::new();
    for args in [
        &["bound", "--value", "4"][..],
        &["infeasible"],
        &["unbounded"],
    ] {
        let report = fixture.rift().arg("report").args(args).output().unwrap();
        assert_eq!(report.status.code(), Some(1)); // parsed, outside a solve
        let obsolete = fixture
            .rift()
            .arg("report")
            .args(args)
            .args(["--evidence", "file"])
            .output()
            .unwrap();
        assert_eq!(obsolete.status.code(), Some(2));
    }
    for args in [["report", "optimal"], ["proof", "finish"]] {
        assert_eq!(
            fixture.rift().args(args).output().unwrap().status.code(),
            Some(2)
        );
    }
}

#[test]
fn no_verify_solves_without_lean_and_records_the_trust_boundary() {
    use rift_core::{claim::TrustLevel, proof::ProofState};
    for (agent, reason) in [
        ("direct_bound", TerminationReason::Optimal),
        ("direct_infeasible", TerminationReason::Infeasible),
        ("direct_unbounded", TerminationReason::Unbounded),
    ] {
        let fixture = Fixture::new();
        let mut cmd = fixture.solve("limit", 10.0, agent != "direct_infeasible", "json");
        if agent == "direct_unbounded" {
            fs::write(
                fixture.temp.path().join("config.toml"),
                "[solver]\nno_verify=true\n",
            )
            .unwrap();
        } else {
            cmd.arg("--no-verify");
        }
        let result = checked(
            cmd.env("RIFT_TEST_CODEX_SCENARIO", agent)
                .env("RIFT_LEAN_PREFIX", fixture.temp.path().join("unavailable"))
                .output()
                .unwrap(),
            0,
        );
        assert_eq!(result.status, reason, "{agent}: {result:?}");
        assert!(result.no_verify);
        assert_eq!(result.termination.trust, Some(TrustLevel::AgentReported));
        assert_eq!(result.proof, ProofState::default());
        assert!(result.proof_finished_ms.is_none() && result.binding.is_none());
        if agent == "direct_bound" {
            assert_eq!(result.primal_trust, Some(TrustLevel::MiplibVerified));
            assert_eq!(result.primal_bound.unwrap().get(), 4.0);
            assert_eq!(result.dual_trust, Some(TrustLevel::AgentReported));
            assert_eq!(result.dual_bound.unwrap().get(), 3.9999);
            let view = result.display_bounds();
            assert_eq!(view.dual.unwrap().trust, TrustLevel::AgentReported);
            assert_eq!(view.gap, result.gap);
            assert!(view.provisional.is_none());
        }
        let root = fixture.root();
        let read_json = |name: &str| {
            serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(name)).unwrap())
                .unwrap()
        };
        assert_eq!(read_json("manifest.json")["controller"]["no_verify"], true);
        assert_eq!(
            read_json("input/status.json")["snapshot"]["no_verify"],
            true
        );
        assert_eq!(read_json("result.json")["no_verify"], true);
        assert!(
            fs::read_to_string(root.join("config.toml"))
                .unwrap()
                .contains("no_verify = true")
        );
        let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
        for forbidden in ["proof_goal_changed", "replay_preloaded", "binding_updated"] {
            assert!(!events.contains(forbidden), "{forbidden}");
        }
    }
}

#[test]
fn agent_unbounded_report_creates_a_goal_without_terminating() {
    let fixture = Fixture::new();
    fs::write(
        &fixture.model,
        MPS.replace("x objective 1 row 1", "x objective -1 row 1"),
    )
    .unwrap();
    let result = checked(
        fixture
            .solve("limit", 8.0, true, "json")
            .env("RIFT_TEST_CODEX_SCENARIO", "unbounded")
            .output()
            .unwrap(),
        0,
    );
    assert!(!result.no_verify);
    assert_eq!(result.status, TerminationReason::TimeLimit);
    assert!(result.proof_finished_ms.is_none());
    assert_eq!(
        result.proof.goal.unwrap().kind,
        rift_core::proof::GoalKind::Unbounded
    );
    assert!(!fixture.root().join("artifacts/evidence").exists());
}

#[test]
#[ignore = "requires RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES"]
fn real_lean_replay_requires_binding_and_rejects_replaced_model_dependencies() {
    use rift_core::{claim::TrustLevel, proof::ProofStatus};
    let f = Fixture::with_lean();
    fs::write(&f.model, include_bytes!("../../../../examples/demand.mps")).unwrap();
    let result = checked(
        f.solve("limit", 160., true, "json")
            .env(
                "RIFT_LEAN_PREFIX",
                std::env::var_os("RIFT_LEAN_PREFIX").unwrap(),
            )
            .args(["--relative-gap", "0.01"])
            .env("RIFT_TEST_CODEX_SCENARIO", "replay_real")
            .output()
            .unwrap(),
        0,
    );
    let root = f.root();
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let transcript = fs::read_to_string(root.join("adaptive/stderr.log")).unwrap_or_default();
    assert_eq!(
        result.status,
        TerminationReason::Optimal,
        "{events}\n{transcript}"
    );
    assert_eq!(result.termination.trust, Some(TrustLevel::LeanReplayed));
    history::check_lean_record(&f, &result);
    let binding = result.binding.as_ref().unwrap();
    assert_eq!(binding.status, rift_core::event::BindingStatus::Passed);
    assert!(binding.base_model_hash.is_some());
    assert_eq!(binding.revision, 1);
    assert_eq!(result.proof.status, ProofStatus::Verified);
    assert_eq!(result.proof.attempts, 3);
    assert!(events.contains("binding_mismatch"));
    assert!(result.proof.source_ms.unwrap() <= result.proof.goal_ms.unwrap());
    assert!(result.proof.preload_ms.is_some());
    let replay = result.proof.replay.as_ref().unwrap();
    assert_eq!(replay.binding_revision, Some(binding.revision));
    assert_eq!(replay.base_model_hash, binding.base_model_hash);
    assert_eq!(replay.native_axiom_count, 2);
    for tactic in ["decide", "bv_decide"] {
        assert!(
            replay
                .native_axioms
                .iter()
                .any(|a| a.contains(&format!("._native.{tactic}.")))
        );
    }
    let published = events.find("\"type\":\"proof_goal_published\"").unwrap();
    let ready = events.find("\"type\":\"proof_goal_ready\"").unwrap();
    assert!(published < ready);
    assert_eq!(events.matches("\"kind\":\"proof_goal\"").count(), 1);
    assert_eq!(result.dual_bound.unwrap().get(), 2.97);
    assert_eq!(result.adaptive.dual_bound.unwrap().get(), 3.);
    assert_eq!(result.relative_gap.unwrap().get(), 0.01);
    assert!(result.proof_finished_ms.is_some());
    assert!(events.contains("forbidden_axiom"));
    let path = root.join(format!(
        "artifacts/proofs/{}.bin",
        result.proof.snapshot.unwrap()
    ));
    assert!(path.metadata().unwrap().permissions().readonly());
    assert_eq!(
        rift_core::ArtifactId::of(&fs::read(path).unwrap()),
        result.proof.snapshot.unwrap()
    );
    eprintln!("Replay result {:?}", result.proof);
}

#[test]
#[ignore = "requires RIFT_LEAN_PREFIX and RIFT_MATHLIB_PACKAGES, plus a working host sandbox"]
fn real_lean_binding_rebuilds_a_frozen_source_snapshot_and_retries() {
    use rift_core::{claim::TrustLevel, event::BindingStatus};
    let f = Fixture::with_lean();
    fs::write(&f.model, include_bytes!("../../../../examples/demand.mps")).unwrap();
    let result = checked(
        f.solve("limit", 240.0, true, "json")
            .env(
                "RIFT_LEAN_PREFIX",
                std::env::var_os("RIFT_LEAN_PREFIX").unwrap(),
            )
            .env("RIFT_TEST_CODEX_SCENARIO", "binding_real")
            .output()
            .unwrap(),
        0,
    );
    let root = f.root();
    let events = fs::read_to_string(root.join("events.jsonl")).unwrap();
    let transcript = fs::read_to_string(root.join("adaptive/stderr.log")).unwrap_or_default();
    assert_eq!(
        result.status,
        TerminationReason::Optimal,
        "{events}\n{transcript}"
    );
    assert_eq!(result.termination.trust, Some(TrustLevel::LeanReplayed));
    let binding = result.binding.unwrap();
    assert_eq!(binding.status, BindingStatus::Passed);
    assert_eq!(binding.revision, 2);
    let replay = result.proof.replay.unwrap();
    assert_eq!(replay.binding_revision, Some(2));
    assert_eq!(replay.base_model_hash, binding.base_model_hash);
    assert!(!root.join("bindings/2/built/.base-model").exists());
    let receipt = |revision| -> serde_json::Value {
        serde_json::from_slice(
            &fs::read(root.join(format!("bindings/{revision}/receipt.json"))).unwrap(),
        )
        .unwrap()
    };
    let bad = receipt(1);
    assert!(
        bad["detail"].as_str().unwrap().contains("column X domain"),
        "{bad}"
    );
    let good = receipt(2);
    assert_eq!(good["verdict"], "passed");
    assert_eq!(good["exporter"], "native");
    assert_eq!(good["model_execution"], "native");
    assert!(!root.join("tools/rift-export").exists());
    assert_eq!(good["revision"], binding.revision);
    assert_eq!(good["snapshot"], binding.snapshot.to_string());
    assert_ne!(good["snapshot"], bad["snapshot"]);
    assert_ne!(good["model_decl_identity"], bad["model_decl_identity"]);
    assert_eq!(good["variable_map"], serde_json::json!([0, 1]));
    assert_eq!(good["dependencies"].as_object().unwrap().len(), 2);
    assert!(good["dependencies"]["Data.Parameters"].is_string());
    assert_eq!(good["original_mps_hash"], result.model_id.to_string());
    assert_eq!(good["session_id"], result.session_id.to_string());
    let path = root.join(format!(
        "artifacts/model-sources/{}.jsonl",
        binding.snapshot
    ));
    assert!(path.metadata().unwrap().permissions().readonly());
    assert_eq!(
        rift_core::ArtifactId::of(&fs::read(path).unwrap()),
        binding.snapshot
    );
}

#[test]
#[ignore = "requires RIFT_LEAN_PREFIX, RIFT_MATHLIB_PACKAGES, RIFT_PYTHON with pinned solvers and host sandbox"]
fn real_lean_solver_premises_expand_once_at_solve_and_never_during_replay() {
    let f = Fixture::with_lean();
    fs::write(&f.model, include_bytes!("../../../../examples/demand.mps")).unwrap();
    let cmd = f
        .solve("limit", 180., true, "json")
        .env(
            "RIFT_LEAN_PREFIX",
            std::env::var_os("RIFT_LEAN_PREFIX").unwrap(),
        )
        .env(
            "RIFT_TEST_SOLVER_PYTHON",
            std::env::var_os("RIFT_PYTHON").unwrap(),
        )
        .args(["--relative-gap", "0.01", "--agent-backends", "open"])
        .env("RIFT_TEST_CODEX_SCENARIO", "solver_real")
        .output()
        .unwrap();
    let root = f.root();
    let transcript = fs::read_to_string(root.join("adaptive/stderr.log")).unwrap_or_default();
    eprintln!("{transcript}");
    let result = checked(cmd, 0);
    history::check_lean_record(&f, &result);
    let verdict = result.proof.replay.as_ref().unwrap();
    eprintln!(
        "Conditional Replay took {} ms including {} ms of solver checks",
        verdict.total_ms, verdict.solver_check_ms
    );
    assert_eq!(result.status, TerminationReason::Optimal);
    assert_eq!(result.proof.attempts, 5);
    assert_eq!(result.proof.status, rift_core::proof::ProofStatus::Verified);
    assert_eq!(verdict.native_axiom_count, 1);
    assert!(verdict.native_axioms[0].contains("start._native.native_decide.ax_"));
    assert_eq!(verdict.solver_premise_count, 6);
    let deps = &verdict.solver_dependencies;
    assert_eq!(deps.len(), 6);
    assert!(
        deps.iter()
            .all(|d| d.model_key.len() == 64 && d.session_id == result.session_id)
    );
    assert_ne!(deps[0].request_id, deps[1].request_id);
    assert_ne!(deps[0].model_key, deps[1].model_key);
    assert_eq!(deps[0].model_hash, deps[1].model_hash);
    assert_eq!(deps[0].request_id, deps[5].request_id);
    assert_eq!(deps[2].normalized_bound.as_deref(), Some("-5/2"));
    assert_eq!(deps[2].offset, "1/2");
    assert_eq!(deps[2].sense, "max");
    assert_eq!(deps[3].native_status, "kUnbounded");
    // The same constructor was solved with opposite objective senses.
    let receipt = |index: usize| -> serde_json::Value {
        let path = root
            .join("tools/solves")
            .join(&deps[index].request_id)
            .join("receipt.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let (max, min) = (receipt(2), receipt(3));
    assert_eq!(receipt(1)["modelSummary"], "sub 0");
    assert_eq!(receipt(4)["modelSummary"], "capped Bool.true");
    assert_eq!(min["reusedDeclarations"], true);
    assert_eq!(min["declarationsHash"], max["declarationsHash"]);
    assert_ne!(min["applicationHash"], max["applicationHash"]);
    assert_ne!(deps[2].model_key, deps[3].model_key);
    assert_eq!(deps[4].native_status, "INFEASIBLE");
    assert_eq!(deps[5].required.as_deref(), Some("297/100"));
    assert_eq!(fs::read_dir(root.join("tools/solves")).unwrap().count(), 5);
    let log = fs::read_to_string(root.join("model-expansions.jsonl")).unwrap();
    // sub, baseModel, capped and scalar need separate native libraries.
    // The second scalar call changes only the argument.
    let reuse: Vec<_> = log
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["reusedExporter"]
                .as_bool()
                .unwrap()
        })
        .collect();
    assert_eq!(reuse, [false, false, false, false, true]);
    let native_log = fs::read_to_string(root.join("tools/export.log")).unwrap();
    assert_eq!(
        native_log.matches("model dependencies in").count(),
        4,
        "{native_log}"
    );
    for dep in deps {
        assert_eq!(log.matches(&dep.request_id).count(), 1);
    }
    assert!(
        result
            .termination
            .detail
            .unwrap()
            .contains("session solver records")
    );
}
