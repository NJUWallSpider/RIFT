use super::verify::Premise;
use super::*;
use serde_json::json;
use uuid::Uuid;

fn session() -> SessionId {
    SessionId(Uuid::new_v4())
}

fn fixture(dir: &Path) -> Result<Record> {
    let id = session();
    let input = dir.join("model.jsonl");
    fs::write(&input, "[\"rift-linear\",1,\"min\",\"-7/3\",0,0]\n")?;
    fs::write(dir.join("backend.mps"), "backend model")?;
    fs::write(dir.join("native.json"), "native result")?;
    let snapshot = dir.join("snapshot.bin");
    fs::write(&snapshot, b"frozen modules")?;
    let job = Job {
        term: Value::Null,
        snapshot,
        id: Uuid::new_v4().simple().to_string(),
        options: json!({"threads":1}),
        backend: "highs".to_owned(),
    };
    let binding = Binding {
        model_key: register::model_key("lib", "highs", "decl", "app"),
        library_hash: "lib".into(),
        declarations_hash: "decl".into(),
        application_hash: "app".into(),
        model_summary: "model".into(),
        snapshot_hash: blake3::hash(b"frozen modules").to_string(),
        declaration_roots: vec!["model".into()],
        reused_declarations: false,
        registration_ms: 1,
        expansion_ms: 2,
    };
    let mut receipt = json!({
        "version":1, "sessionId":id, "requestId":job.id, "options":job.options,
        "solver":"highs", "solverVersion":"1.16.1", "adapterHash":adapter_hash(),
        "modelHash":sha(&input)?, "backendModelHash":sha(&dir.join("backend.mps"))?,
        "nativeHash":sha(&dir.join("native.json"))?,
        "raw":{"status":"optimalReported","nativeStatus":"kOptimal",
               "bestBound":"1/3","boundSource":"lp_dual_rational","objective":"123/1"}
    });
    receipt
        .as_object_mut()
        .unwrap()
        .extend(serde_json::to_value(&binding)?.as_object().unwrap().clone());
    fs::write(dir.join("receipt.json"), receipt.to_string())?;
    let record = Record::read(&job, &input, &binding, dir, id)?;
    receipt["modelKey"] = json!("forged");
    fs::write(dir.join("receipt.json"), receipt.to_string())?;
    assert!(Record::read(&job, &input, &binding, dir, id).is_err());
    receipt["modelKey"] = json!(binding.model_key);
    fs::write(dir.join("receipt.json"), receipt.to_string())?;
    Ok(record)
}

#[test]
fn records_are_bound_to_session_and_all_artifacts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut record = fixture(dir)?;
    let id = record.receipt.session_id;
    assert!(record.validate(dir, session()).is_err());
    for filename in ["model.jsonl", "backend.mps", "native.json", "receipt.json"] {
        let path = dir.join(filename);
        let original = fs::read(&path)?;
        fs::write(&path, "changed")?;
        assert!(record.validate(dir, id).is_err());
        fs::write(&path, original)?;
    }
    record.validate(dir, id)?;
    fs::write(&record.snapshot, "changed")?;
    assert!(record.check_snapshot().is_err());
    record.receipt.binding.application_hash.push('0');
    assert!(record.validate(dir, id).is_err());
    record.receipt.binding.application_hash.pop();
    record.receipt.solver_version = "other".into();
    assert!(record.validate(dir, id).is_err());
    record.receipt.solver_version = "1.16.1".into();
    record.receipt.adapter_hash.clear();
    assert!(record.validate(dir, id).is_err());
    Ok(())
}

#[test]
fn bounds_are_exact_normalized_and_require_a_global_source() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut r = fixture(tmp.path())?;
    let bound = |q: &str| Premise {
        kind: GoalKind::LowerBound,
        required: Some(q.into()),
    };
    assert_eq!(r.supports(&bound("1/3"))?.as_deref(), Some("1/3"));
    assert!(
        r.supports(&bound("333333333333333334/1000000000000000000"))
            .is_err()
    );
    assert!(r.supports(&bound("0")).is_ok());
    r.sense = "max".into();
    assert!(r.supports(&bound("-1/3")).is_ok());
    assert!(r.supports(&bound("0")).is_err());
    r.receipt.raw.best_bound = None;
    assert!(r.supports(&bound("-1000")).is_err());
    r.receipt.raw.best_bound = Some("0/1".into());
    r.receipt.raw.bound_source = Some("objective".into());
    assert!(r.supports(&bound("0")).is_err());
    r.receipt.raw.bound_source = Some("best_objective_bound".into());
    assert!(r.supports(&bound("0")).is_err());
    r.receipt.solver = "cpSat".into();
    r.receipt.raw.best_bound = Some("5/2".into());
    for (status, native) in [
        ("feasibleReported", "FEASIBLE"),
        ("optimalReported", "OPTIMAL"),
    ] {
        r.receipt.raw.status = status.into();
        r.receipt.raw.native_status = native.into();
        assert_eq!(r.supports(&bound("-3"))?.as_deref(), Some("-5/2"));
        assert!(r.supports(&bound("-2")).is_err());
    }
    r.receipt.raw.status = "unknown".into();
    r.receipt.raw.native_status = "UNKNOWN".into();
    assert!(r.supports(&bound("-3")).is_err());
    Ok(())
}

#[test]
fn ambiguous_or_inconsistent_status_cannot_authorize_a_premise() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut r = fixture(tmp.path())?;
    let infeasible = Premise {
        kind: GoalKind::Infeasible,
        required: None,
    };
    let ray = Premise {
        kind: GoalKind::Unbounded,
        required: None,
    };
    let bound = Premise {
        kind: GoalKind::LowerBound,
        required: Some("0".into()),
    };
    for (status, native) in [
        ("infeasibleOrUnbounded", "kUnboundedOrInfeasible"),
        ("unknown", "kUnknown"),
        ("timeLimit", "kTimeLimit"),
        ("infeasibleReported", "kUnbounded"),
        ("error", "kOptimal"),
        ("optimalReported", "kTimeLimit"),
    ] {
        r.receipt.raw.status = status.into();
        r.receipt.raw.native_status = native.into();
        for premise in [&infeasible, &ray, &bound] {
            assert!(r.supports(premise).is_err());
        }
    }
    r.receipt.raw.status = "timeLimit".into();
    r.receipt.raw.bound_source = Some("mip_dual_bound".into());
    assert!(r.supports(&bound).is_ok());
    assert!(r.supports(&infeasible).is_err());
    assert!(r.supports(&ray).is_err());
    Ok(())
}

#[tokio::test]
async fn queued_solves_obey_policy_and_release_permits_on_cancellation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let id = session();
    let service = Service::new(
        id,
        PathBuf::new(),
        tmp.path().into(),
        "highs".into(),
        2,
        "lib".into(),
    );
    let job = |backend: &str, threads: u32| Job {
        id: "job".into(),
        term: Value::Null,
        snapshot: PathBuf::new(),
        backend: backend.into(),
        options: json!({"timeLimitMs": 10, "threads": threads}),
    };
    let budget = Semaphore::new(2);
    for (backend, threads, error) in [
        ("cpSat", 1, "not authorized"),
        ("highs", 3, "thread budget"),
    ] {
        let err = service
            .reserve(&job(backend, threads), &budget)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(error));
    }
    let other = budget.acquire().await?;
    let job = job("highs", 2);
    let pending = service.reserve(&job, &budget);
    assert!(
        tokio::time::timeout(Duration::from_millis(20), pending)
            .await
            .is_err()
    );
    drop(other);
    assert_eq!(budget.available_permits(), 2);
    assert!(service.records.lock().unwrap().is_empty());
    Ok(())
}
