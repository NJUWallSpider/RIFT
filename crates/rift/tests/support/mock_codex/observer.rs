//! Validate Observer updates and send deterministic reports.
use super::*;

pub(super) fn turn(
    output: &mut impl Write,
    scenario: &str,
    params: &Value,
    id: Value,
    turns: usize,
) -> Result<()> {
    let turn = format!("turn-{turns}");
    send(output, json!({"id":id,"result":{"turn":{"id":turn}}}))?;
    ensure!(
        params["permissions"] == "rift-observer",
        "observer must have a separate profile"
    );
    let prompt = params["input"][0]["text"]
        .as_str()
        .context("observer prompt")?;
    if turns == 1 {
        ensure!(
            (prompt.contains("RIFT · Solving Observer") || prompt.contains("RIFT · 求解观察者")),
            "first observer turn must include observer.md"
        );
    } else {
        ensure!(
            !(prompt.contains("RIFT · Solving Observer") || prompt.contains("RIFT · 求解观察者")),
            "subsequent observer turns should only send observer-update.md"
        );
    }
    let update_json = extract_fenced_json(prompt)?;
    let readable = &update_json["readable_paths"];
    let solo = update_json["snapshot"]["baseline"]["status"] == "disabled";
    let has_baseline = |v: &Value| if solo { v.is_null() } else { v.is_string() };
    ensure!(
        update_json["display_bounds"].is_object(),
        "missing decision bounds"
    );
    ensure!(
        has_baseline(&readable["baseline_log"])
            && readable["adaptive_workspace"].is_string()
            && readable["adaptive_transcript"].is_string()
            && readable["bindings"]
                .as_str()
                .is_some_and(|p| p.ends_with("/bindings"))
            && readable.get("proof_workspace").is_none()
            && readable["events"].is_string()
            && readable["status"].is_string(),
        "observer update missing readable_paths: {update_json}"
    );
    let excerpts = &update_json["log_excerpts"];
    ensure!(
        (if solo {
            excerpts["baseline_log"].is_null()
        } else {
            excerpts["baseline_log"]["text"] == "Baseline log fixture"
        }) && excerpts["adaptive_transcript"]["text"] == "Adaptive log fixture"
            && excerpts.get("proof_transcript").is_none()
            && prompt.contains("snapshot.binding"),
        "observer update missing log excerpts: {update_json}"
    );
    if scenario != "observer_silent" {
        let message = if scenario == "binding_progress"
            && update_json["snapshot"]["binding"]["revision"] == 2
            && update_json["snapshot"]["binding"]["status"] == "failed"
        {
            ensure!(
                update_json["snapshot"]["proof_finished_ms"].is_null(),
                "binding triggered proof finish"
            );
            "The second model binding failed."
        } else {
            "Observed solver progress."
        };
        send(
            output,
            json!({"method":"item/completed","params":{
                "threadId":"test-thread","item":{"type":"agentMessage","text":message}
            }}),
        )?;
    }
    send(
        output,
        json!({"method":"thread/tokenUsage/updated","params":{
            "threadId":"test-thread","turnId":turn,"tokenUsage":{
                "total":{"inputTokens":9,"cachedInputTokens":0,"outputTokens":4,"reasoningOutputTokens":1}
            }
        }}),
    )?;
    send(
        output,
        json!({"method":"turn/completed","params":{
            "threadId":"test-thread","turn":{"id":turn,"status":"completed"}
        }}),
    )?;
    Ok(())
}
