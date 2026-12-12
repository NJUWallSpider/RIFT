"""Aggregate machine-readable Proof Agent benchmark results by stage and category."""

from collections import Counter, defaultdict
from statistics import mean, median


MEASURES = ("verified", "disproved", "unknown", "error", "cancelled")


def percentage(numerator, denominator):
    return f"{numerator}/{denominator} ({100 * numerator / denominator:.1f}%)" if denominator else "—"


def field(value):
    return str(value).replace("|", r"\|").replace("\n", " ")


def groups(rows, key):
    result = defaultdict(list)
    for row in rows:
        result[key(row)].append(row)
    return sorted(result.items())


def attempts(rows):
    return [row for row in rows if row["attempted"] and row["exact_semantics_support"] not in {"unsupported", "invalid"}]


def rate_row(label, rows):
    attempted = attempts(rows)
    counts = Counter(row["verdict"] for row in attempted)
    # Hashes deduplicate several claims, repeated replays, and any repeated alias for the same model.
    model_hashes = {row["model_hash"] for row in attempted if row["model_hash"]}
    unknown_hashes = {row["instance_id"] for row in attempted if not row["model_hash"]}
    true_bounds = [row for row in attempted if row.get("expected_verdict") == "verified"]
    false_bounds = [row for row in attempted if row.get("expected_verdict") == "disproved"]
    return [label, len(rows), len(attempted), len(model_hashes), len(unknown_hashes),
            *(percentage(counts[verdict], len(attempted)) for verdict in MEASURES),
            percentage(sum(row["verdict"] == "verified" for row in true_bounds), len(true_bounds)),
            percentage(sum(row["verdict"] == "disproved" for row in false_bounds), len(false_bounds))]


def time_sample(rows, key):
    values = [row[key] / 1000 for row in rows if row.get(key) is not None]
    return [len(values), f"{mean(values):.3f}", f"{median(values):.3f}"] if values else [0, "—", "—"]


def table(header, rows):
    result = ["| " + " | ".join(header) + " |", "| " + " | ".join(["---"] * len(header)) + " |"]
    result.extend("| " + " | ".join(map(field, row)) + " |" for row in rows)
    return "\n".join(result)


def format_summary(rows):
    headings = ["组别", "记录数", "证明尝试数", "不同模型哈希", "缺哈希的实例 ID", "Proof Success Rate",
                "Disproof Rate", "Unknown Rate", "Error Rate", "Cancelled Rate", "正确界证明率", "错误界证伪率"]
    lines = [
        "# RIFT Proof Agent Phase 2 自动汇总",
        "总体比率以已尝试的任务为分母，排除已确认不受支持与无效的输入。尚未确认转换支持的已尝试任务计入分母，因此启动失败和早期错误保留在统计中。正确界证明率与错误界证伪率分别以已标注的正确界和错误界为分母。未执行的任务在状态表中计数。同一模型的多条 Claim 与重跑按模型哈希去重计算实例数。",
        "`A` 为预先编写 Lean 证明项的确定性验证，`B.synthetic` 为真实 Proof Agent 使用人工算例证据，`B.historical` 为真实 Proof Agent 使用历史 Adaptive 资料，`C` 为 Strict 集成。各组的任务构成和难度不同。",
        "## 按实验阶段",
        table(headings, (rate_row(label, items) for label, items in groups(rows, lambda row: row["suite"]))),
    ]
    batches = groups(rows, lambda row: (row["suite"], row.get("experiment_id", "未标注")))
    if len(batches) > len({row["suite"] for row in rows}):
        lines.extend(["## 按实验批次",
                      "修订后重跑或证据对照各有独立批次。阶段总表中的尝试数包含这些重复运行。",
                      table(headings, (rate_row(f"{suite} / {batch}", items) for (suite, batch), items in batches))])
    lines.extend(["## 按阶段与数学证明类型",
                  table(headings, (rate_row(f"{suite} / {category}", items) for (suite, category), items in groups(
                      rows, lambda row: (row["suite"], row["mathematical_proof_category"]))))])
    style_rows = [row for row in rows if row["suite"] == "B.synthetic" and row.get("reasoning_style")]
    if style_rows:
        lines.extend(["## 真实 Proof Agent 与人工证据类型",
                      "证据类型和模型结构可能同时变化。表中样本不足以单独归因于证据类型。",
                      table(headings, (rate_row(label, items) for label, items in groups(
                          style_rows, lambda row: row["reasoning_style"])))])
    strict_rows = [row for row in rows if row["suite"] == "C"]
    if strict_rows:
        lines.extend(["## Strict 集成运行来源",
                      table(headings, (rate_row(label, items) for label, items in groups(
                          strict_rows, lambda row: " / ".join(row["provenance"][key] for key in
                                                               ("adaptive_agent", "proof_agent", "worker", "solver")))))])
    lines.append("## 输入支持、预期和运行状态")
    states = []
    timings = []
    failures = []
    exclusions = []
    for suite, items in groups(rows, lambda row: row["suite"]):
        support = Counter(row["exact_semantics_support"] for row in items)
        matches = Counter(row["matches_expected"] for row in items)
        states.append([suite, support["supported"], support["unsupported"], support["invalid"],
                       support["unconfirmed"], sum(not row["attempted"] for row in items), matches[True], matches[False]])
        for label, group in [("全部可用计时", attempts(items)),
                             ("通过证明或反例验证", [row for row in attempts(items) if row["verdict"] in {"verified", "disproved"}])]:
            # Fixture preparation reads a supplied proof, so generation statistics are left empty for A.
            measured = [row for row in group if not row["provenance"].get("timing_perturbed")]
            gen = time_sample(measured, "proof_generation_ms") if suite != "A" else [0, "—", "—"]
            times = [*gen, *time_sample(measured, "lean_verification_ms"), *time_sample(measured, "total_task_ms")]
            timings.append([suite, label, *times])
        failed = [row for row in items if row["attempted"] and row["exact_semantics_support"] == "supported"
                  and row["verdict"] not in {"verified", "disproved"}]
        counts = Counter(row.get("failure_category") or "unattributed" for row in failed)
        failures.extend([suite, name, percentage(count, len(failed))] for name, count in sorted(counts.items()))
        for label, group in (
            ("输入拒绝", [row for row in items if row["attempted"] and row["exact_semantics_support"] in {"unsupported", "invalid"}]),
            ("未执行", [row for row in items if not row["attempted"]]),
            ("模型支持未确认", [row for row in items if row["attempted"] and row["exact_semantics_support"] == "unconfirmed"]),
        ):
            counts = Counter(row.get("failure_category") or "unattributed" for row in group)
            exclusions.extend([suite, label, name, count] for name, count in sorted(counts.items()))
    lines.extend([
        table(["阶段", "支持", "不支持", "无效输入", "未确认", "未执行", "符合预期", "偏离预期"], states),
        "## 耗时",
        "时间单位为秒。每项只计有记录的样本。人为改变 Baseline 时序的运行排除在计时汇总外。",
        table(["阶段", "样本筛选", "证明生成 N", "平均", "中位数", "Lean 验证 N", "平均", "中位数",
               "总任务 N", "平均", "中位数"], timings),
        "## 已尝试且支持精确语义的任务失败原因",
        "分母为该阶段已尝试、确认为支持精确语义且结果为 `unknown`、`error` 或 `cancelled` 的任务。这里只统计可观察的失败阶段。",
        table(["阶段", "原因", "占比"], failures),
        "## 输入拒绝与其余非证明失败记录",
        table(["阶段", "记录状态", "原因", "数量"], exclusions),
    ])
    return "\n\n".join(lines) + "\n"


def write_summary(rows, output):
    rendered = format_summary(rows)
    if output:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(rendered, encoding="utf-8")
    else:
        print(rendered, end="")
