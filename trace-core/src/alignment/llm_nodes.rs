// ============================================================================
// 对齐流水线 LLM 节点封装（P5-C3d）
// ----------------------------------------------------------------------------
// 移植自前端 graphs/matchingGraph.js（match/review/planReview）+
// graphs/verificationGraph.js（execute/consistencyCheck/summarize）的 LLM 节点。
// 每个节点 = 取消检查 + prompt 构造（prompts.rs）+ structured_call（import::llm）
// + 结果后处理（附加 clause_id / 补全 ref / verify_check 兜底）。
// 判定节点（match/review/execute/consistency/两处门控复核）一律走 `judgment_call`：
// 温度钉死 0 + 固定 seed，使同一输入重跑逐字一致（WP-05，结论记录可复现的前提）。
// 唯一例外是 summarize（纯生成，不参与判定），保留用户可配温度。
// 纯编排（fan-out / 并发 / 事件）在 C4 pipeline 层；本模块是单节点执行体。
// ============================================================================
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde_json::{json, Value};

use super::check_plan::to_flat_table;
use super::pipeline::PipelineError;
use super::prompts::{
    consistency_prompt, execute_prompt, match_prompt, match_review_prompt, summary_prompt,
};
use super::schemas::{
    checks_schema, clause_match_schema, internal_logic_schema, match_judgment_schema,
    summary_schema,
};
use super::verify::verify_check;
use crate::import::llm::{judgment_call, structured_call, LlmSettings};
use crate::prompt_guard::{head, untrusted};

/// ③ match 节点：单条款 × 候选项 → 判定列表（附加 clause_id）
#[allow(clippy::too_many_arguments)]
pub fn run_match(
    settings: &LlmSettings,
    standard: &Value,
    clause: &Value,
    candidates: &[Value],
    concept_ctx: Option<&Value>,
    chapter_ctx: Option<&Value>,
    concept_matched_ids: &[String],
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<Value>, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    let prompt = match_prompt(
        standard,
        clause,
        candidates,
        standard.get("domain").and_then(|v| v.as_str()),
        concept_ctx,
        chapter_ctx,
        concept_matched_ids,
    );
    let out = judgment_call(settings, &prompt, clause_match_schema())?;
    let clause_id = clause
        .get("clause_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let judgments: Vec<Value> = out
        .get("matches")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|j| {
            j.is_object()
                && j.get("item_id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.is_empty())
        })
        .map(|mut j| {
            if let Some(obj) = j.as_object_mut() {
                // JS `{ clause_id, ...j }`：clause_id 在前
                let mut new_obj = serde_json::Map::new();
                new_obj.insert("clause_id".into(), Value::String(clause_id.to_string()));
                for (k, v) in obj.iter() {
                    new_obj.insert(k.clone(), v.clone());
                }
                *obj = new_obj;
            }
            j
        })
        .collect();
    Ok(judgments)
}

/// ③ planReview（纯函数）：复核范围 = matched 且（low 全量 + medium 非 exact）
pub fn plan_review_queue(judgments: &[Value]) -> Vec<Value> {
    judgments
        .iter()
        .filter(|j| {
            j.get("matched").and_then(|v| v.as_bool()) == Some(true)
                && matches!(
                    j.get("confidence").and_then(|v| v.as_str()),
                    Some("low") | Some("medium")
                )
                && (j.get("confidence").and_then(|v| v.as_str()) == Some("low")
                    || j.get("match_type").and_then(|v| v.as_str()) != Some("exact"))
        })
        .cloned()
        .collect()
}

/// ③ review 节点：低/中置信判定复核 → 最终判定（附加 clause_id）
pub fn run_review(
    settings: &LlmSettings,
    standard: &Value,
    clause: &Value,
    item: &Value,
    first_pass: &Value,
    report: &Value,
    cancel: &Arc<AtomicBool>,
) -> Result<Value, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    let prompt = match_review_prompt(
        standard,
        clause,
        item,
        first_pass,
        standard.get("domain").and_then(|v| v.as_str()),
        Some(report),
    );
    let final_j = judgment_call(settings, &prompt, match_judgment_schema())?;
    // 复核输出是单个 matchJudgment（JS 用 matchJudgmentSchema）；附加 clause_id
    let clause_id = clause
        .get("clause_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut obj = serde_json::Map::new();
    obj.insert("clause_id".into(), Value::String(clause_id.to_string()));
    if let Some(f) = final_j.as_object() {
        for (k, v) in f.iter() {
            obj.insert(k.clone(), v.clone());
        }
    }
    Ok(Value::Object(obj))
}

/// ④b execute 节点：单映射的 zen code 执行器 + llm 执行器 + verify_check 兜底
///
///   - 数据异常 check（实例化时已检测，直接报告）
///   - zen 求值（jdm 决策表）；confidence=false → 降级 LLM
///   - llm 执行器：定性/方法/spec 缺失项 + zen 降级项，一次调用
#[allow(clippy::too_many_arguments)]
pub fn run_execute(
    settings: &LlmSettings,
    plan: &Value,
    standard: &Value,
    clause: &Value,
    item: &Value,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<Value>, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    let mapping_key = plan
        .get("mapping_key")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let standard_ref = plan.get("standard_ref").cloned().unwrap_or(Value::Null);
    let report_ref = plan.get("report_ref").cloned().unwrap_or(Value::Null);
    let plan_source = plan
        .get("plan_source")
        .and_then(|v| v.as_str())
        .unwrap_or("llm");
    let item_id = item.get("item_id").and_then(|v| v.as_str()).unwrap_or("");

    let flat_table: crate::rules::features::FlatTable =
        serde_json::from_value(to_flat_table(item)).unwrap_or_default();

    let mut checks: Vec<Value> = Vec::new();
    let mut zen_fallback: Vec<Value> = Vec::new();
    let plan_checks = plan
        .get("checks")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    // 1. code 执行器（确定性，无 LLM）
    for c in plan_checks
        .iter()
        .filter(|c| c.get("executor").and_then(|v| v.as_str()) == Some("code"))
    {
        let check_id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let check_type = c.get("check_type").and_then(|v| v.as_str()).unwrap_or("");
        let limit_text = c.get("limit_text").cloned().unwrap_or(Value::Null);
        let spec = c.get("spec").cloned().unwrap_or(Value::Null);
        let jdm = c.get("jdm").and_then(|v| v.as_str()).map(|s| s.to_string());

        // v21: 数据异常 check（实例化时已检测完毕，直接报告结果）
        if check_type == "数据异常" && spec.get("type").and_then(|v| v.as_str()) == Some("anomaly")
        {
            let severity = spec.get("severity").and_then(|v| v.as_str()).unwrap_or("");
            let measured = spec
                .get("cells")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|cell| {
                    cell.get("row").and_then(|v| v.as_str()).map(|r| {
                        (
                            r.to_string(),
                            cell.get("value").cloned().unwrap_or(Value::Null),
                        )
                    })
                })
                .collect::<serde_json::Map<String, Value>>();
            checks.push(json!({
                "check_id": check_id,
                "report_item_id": item_id,
                "mapping_key": mapping_key,
                "check_type": "数据异常",
                "result": if severity == "error" { "fail" } else { "borderline" },
                "borderline": severity != "error",
                "measured": measured,
                "limit": limit_text,
                "note": format!("数据异常检测：{}", limit_text.as_str().unwrap_or("")),
                "standard_ref": standard_ref,
                "report_ref": report_ref,
                "executor": "code",
                "plan_source": plan_source,
                "computed": { "anomaly_type": spec.get("anomaly_type").cloned().unwrap_or(Value::Null) },
                "conflict": false
            }));
            continue;
        }

        // zen 求值（JDM 决策表）；求值失败 → zen_r=None → 落入下方 LLM 兜底分支
        let zen_r: Option<crate::rules::evaluate::EvalOutcome> = match jdm.as_deref() {
            Some(j) => match crate::rules::evaluate::evaluate_sync(j, &spec, &flat_table) {
                Ok(o) => Some(o),
                Err(e) => {
                    crate::import::blog::log(&format!(
                        "[zen] 求值失败（{mapping_key} {check_id}），降级 LLM 执行器: {e}"
                    ));
                    None
                }
            },
            None => None,
        };
        if let Some(z) = &zen_r {
            if !z.confidence {
                // zen 不介入（定位歧义/单位不可比）→ 降级 LLM 执行器
                zen_fallback.push(c.clone());
                continue;
            }
            let measured = z
                .worst
                .as_ref()
                .and_then(|w| {
                    let row = w.get("row").and_then(|r| r.as_str())?;
                    Some(serde_json::Map::from_iter(vec![(
                        row.to_string(),
                        w.get("value").cloned().unwrap_or(Value::Null),
                    )]))
                })
                .unwrap_or_default();
            checks.push(json!({
                "check_id": check_id,
                "report_item_id": item_id,
                "mapping_key": mapping_key,
                "check_type": check_type,
                "result": z.verdict.as_deref().unwrap_or("pending"),
                "borderline": z.verdict.as_deref() == Some("borderline"),
                "measured": measured,
                "limit": limit_text,
                "note": format!("zen 规则执行：{}", z.detail),
                "standard_ref": standard_ref,
                "report_ref": report_ref,
                "executor": "zen",
                "plan_source": plan_source,
                "computed": z.computed.clone().unwrap_or(Value::Null),
                "conflict": false
            }));
        } else {
            // 无 jdm 或 zen 求值失败 → 降级 LLM 执行器
            zen_fallback.push(c.clone());
        }
    }

    // 2. llm 执行器（定性/方法/spec 缺失项 + zen 降级项）
    // 降级项必须同时进 prompt 待完成清单（execute_prompt 的 zen_failed）与回填池，
    // 否则会被「已覆盖勿重复输出」指示静默丢弃。
    let llm_checks: Vec<Value> = plan_checks
        .iter()
        .filter(|c| c.get("executor").and_then(|v| v.as_str()) == Some("llm"))
        .cloned()
        .chain(zen_fallback.iter().cloned())
        .collect();
    if !llm_checks.is_empty() {
        let prompt = execute_prompt(standard, clause, item, plan, &zen_fallback);
        if let Ok(out) = judgment_call(settings, &prompt, checks_schema()) {
            // LLM 输出 schema 无编号字段；用 limit 文本（schema 必填）精确匹配回填方案 CK 编号
            let mut pool = llm_checks;
            for c in out
                .get("checks")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
            {
                let mut merged = json!({
                    "report_item_id": item_id,
                    "mapping_key": mapping_key,
                    "executor": "llm"
                });
                if let (Some(mobj), Some(cobj)) = (merged.as_object_mut(), c.as_object()) {
                    for (k, v) in cobj.iter() {
                        mobj.insert(k.clone(), v.clone());
                    }
                }
                // LLM 可能漏返 standard_ref / report_ref，用方案上下文补全
                if merged
                    .get("standard_ref")
                    .and_then(|v| v.as_str())
                    .is_none_or(|s| s.is_empty())
                {
                    if let Some(mobj) = merged.as_object_mut() {
                        mobj.insert("standard_ref".into(), standard_ref.clone());
                    }
                }
                if merged.get("report_ref").is_none() {
                    if let Some(mobj) = merged.as_object_mut() {
                        mobj.insert("report_ref".into(), report_ref.clone());
                    }
                }
                if merged
                    .get("check_id")
                    .and_then(|v| v.as_str())
                    .is_none_or(str::is_empty)
                {
                    if let Some(idx) = merged
                        .get("limit")
                        .and_then(|v| v.as_str())
                        .and_then(|lt| find_check_by_limit(&pool, lt))
                    {
                        let src = pool.swap_remove(idx);
                        if let Some(id) = src.get("id").and_then(|v| v.as_str()) {
                            if let Some(mobj) = merged.as_object_mut() {
                                mobj.insert("check_id".into(), Value::String(id.to_string()));
                            }
                        }
                    }
                }
                // 单值确定性复核兑底（verify_check 三向拦截）
                checks.push(verify_check(&merged));
            }
        }
    }
    Ok(checks)
}

/// LLM 输出回填编号用：按 limit 文本在待执行方案项里找首个精确匹配（消费式，调用方 swap_remove）
fn find_check_by_limit(pool: &[Value], limit: &str) -> Option<usize> {
    pool.iter()
        .position(|s| s.get("limit_text").and_then(|v| v.as_str()) == Some(limit))
}

/// ④c consistencyCheck 节点：报告内部逻辑三维度自洽性
pub fn run_consistency(
    settings: &LlmSettings,
    report: &Value,
    checks: &[Value],
    missing: &[Value],
    aligned_standard_nos: &[String],
    cancel: &Arc<AtomicBool>,
) -> Result<Value, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    let prompt = consistency_prompt(report, checks, missing, aligned_standard_nos);
    let out = judgment_call(settings, &prompt, internal_logic_schema())?;
    Ok(out)
}

/// ④d summarize 节点：整体结论 + 证据链
pub fn run_summarize(
    settings: &LlmSettings,
    report: &Value,
    standards: &[Value],
    matrix: &[Value],
    verification: &Value,
    domain: Option<&str>,
    cancel: &Arc<AtomicBool>,
) -> Result<Value, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    let prompt = summary_prompt(report, standards, matrix, verification, domain);
    let out = structured_call(settings, None, &prompt, summary_schema())?;
    Ok(out)
}

/// 本体标引条目 → 可读文本行（概念名 + 属性名=值）
fn format_ontology_entries(entries: &[Value], snapshot: &Value) -> String {
    let c_name: std::collections::HashMap<String, String> = snapshot
        .get("concepts")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let (Some(id), Some(name)) = (
                c.get("id").and_then(|v| v.as_str()),
                c.get("name").and_then(|v| v.as_str()),
            ) else {
                return None;
            };
            Some((id.to_string(), name.to_string()))
        })
        .collect();
    let p_name: std::collections::HashMap<String, String> = snapshot
        .get("properties")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let (Some(id), Some(name)) = (
                p.get("id").and_then(|v| v.as_str()),
                p.get("name").and_then(|v| v.as_str()),
            ) else {
                return None;
            };
            Some((id.to_string(), name.to_string()))
        })
        .collect();
    let mut lines = Vec::new();
    for e in entries {
        let c_id = e.get("conceptId").and_then(|v| v.as_str()).unwrap_or("");
        let c = c_name
            .get(c_id)
            .cloned()
            .unwrap_or_else(|| c_id.to_string());
        if let Some(p_id) = e
            .get("propertyId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            let p = p_name
                .get(p_id)
                .cloned()
                .unwrap_or_else(|| p_id.to_string());
            let val = e
                .get("propertyValue")
                .and_then(|v| v.as_str())
                .unwrap_or("—");
            lines.push(format!("{} · {} = {}", c, p, val));
        } else {
            lines.push(format!("概念：{}", c));
        }
    }
    if lines.is_empty() {
        "  （无）".to_string()
    } else {
        lines
            .iter()
            .map(|l| format!("  {}", l))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// ⑤a 本体门控 LLM 二阶段复核（ontologyVerdict.js）
/// 一阶段判 not_applicable 时复核；返回 {applies, reason}；无范围原文且双侧标引均空 → Ok(None)
pub fn review_ontology_applicability(
    settings: &LlmSettings,
    standard: &Value,
    snapshot: &Value,
    std_entries: &[Value],
    rep_entries: &[Value],
    gate: &Value,
    cancel: &Arc<AtomicBool>,
) -> Result<Option<Value>, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    let scope_text = standard
        .get("scope_metadata")
        .and_then(|v| v.get("scope_text"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if scope_text.is_empty() && std_entries.is_empty() && rep_entries.is_empty() {
        return Ok(None);
    }
    let std_no = standard
        .get("standard_no")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let std_name = standard
        .get("standard_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let gate_reasons = gate
        .get("reasons")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| r.as_str())
                .collect::<Vec<_>>()
                .join("；")
        })
        .unwrap_or_default();
    let scope_block = if scope_text.is_empty() {
        String::new()
    } else {
        format!("标准范围原文：\n{}\n", untrusted(scope_text))
    };
    let prompt = format!(
        "{}标准：{}《{}》\n{}标准本体标引：\n{}\n\n报告本体标引：\n{}\n\n规则引擎判定理由：{}\n\n请结合范围原文与双侧标引判断：该标准是否实际适用于该报告？\n注意概念间的语义包含关系（如 主变/变压器、GIS/组合电器、油浸式/变压器）。\n只有当你能明确确认标准不覆盖报告涉及的设备/参数时才判不适用；证据不足或不确定时判适用。\n只返回 JSON：\n{{\"applies\": true或false, \"reason\": \"简要理由\"}}",
        head("你是标准适用范围判定引擎。规则引擎基于本体标引判定「标准不适用于报告」，请你复核该结论是否成立。"),
        std_no,
        untrusted(std_name),
        scope_block,
        untrusted(&format_ontology_entries(std_entries, snapshot)),
        untrusted(&format_ontology_entries(rep_entries, snapshot)),
        untrusted(&gate_reasons)
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "applies": {"type": "boolean", "description": "该标准是否实际适用于该报告"},
            "reason": {"type": "string", "description": "简要理由（1 句）"}
        },
        "required": ["applies", "reason"]
    });
    let out = judgment_call(settings, &prompt, &schema)?;
    Ok(Some(out))
}

/// ⑤b 章节硬门控 LLM 二阶段复核（chapterVerdict.js）
/// 批量复核被规则排除的 declared 章节；返回 章节号 → {applies, reason}；无输入 → Ok(None)
pub fn review_chapter_exclusions(
    settings: &LlmSettings,
    standard: &Value,
    report: &Value,
    excluded: &[Value],
    snapshot: &Value,
    cancel: &Arc<AtomicBool>,
) -> Result<Option<std::collections::HashMap<String, Value>>, PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    if excluded.is_empty() {
        return Ok(None);
    }
    let concept_names: std::collections::HashMap<String, String> = snapshot
        .get("concepts")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let (Some(id), Some(name)) = (
                c.get("id").and_then(|v| v.as_str()),
                c.get("name").and_then(|v| v.as_str()),
            ) else {
                return None;
            };
            Some((id.to_string(), name.to_string()))
        })
        .collect();
    let ch_by_id: std::collections::HashMap<&str, &Value> = standard
        .get("chapters")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| {
            c.get("chapterId")
                .and_then(|v| v.as_str())
                .map(|id| (id, c))
        })
        .collect();
    let subject = report.get("subject").cloned().unwrap_or(Value::Null);
    let subject_text = subject
        .as_object()
        .map(|obj| {
            obj.iter()
                .map(|(k, v)| {
                    let vs = if let Some(arr) = v.as_array() {
                        arr.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join("、")
                    } else {
                        v.as_str().unwrap_or("").to_string()
                    };
                    format!("{}：{}", k, vs)
                })
                .collect::<Vec<_>>()
                .join("；")
        })
        .unwrap_or_default();
    let scope_text = standard
        .get("scope_metadata")
        .and_then(|v| v.get("scope_text"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let std_no = standard
        .get("standard_no")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let std_name = standard
        .get("standard_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let ch_blocks: Vec<String> = excluded
        .iter()
        .map(|ex| {
            let ch_id = ex.get("chapterId").and_then(|v| v.as_str()).unwrap_or("");
            let ch: Value = ch_by_id.get(ch_id).cloned().cloned().unwrap_or(Value::Null);
            let title = ch.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let scope = ch
                .get("scope")
                .and_then(|v| v.as_str())
                .unwrap_or("（无原文）");
            let names = ch
                .get("concepts")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|e| {
                            let cid = e.get("conceptId").and_then(|v| v.as_str()).unwrap_or("");
                            concept_names
                                .get(cid)
                                .cloned()
                                .unwrap_or_else(|| cid.to_string())
                        })
                        .collect::<Vec<_>>()
                        .join("、")
                })
                .unwrap_or_default();
            let reason = ex.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            format!(
                "[{}] {}\n  声明范围：{}\n  主题概念：{}\n  规则排除理由：{}",
                ch_id,
                title,
                scope,
                if names.is_empty() {
                    "（无）"
                } else {
                    &names
                },
                reason
            )
        })
        .collect();
    let ch_block = ch_blocks.join("\n\n");
    let scope_cut = scope_text
        .char_indices()
        .nth(400)
        .map(|(i, _)| i)
        .unwrap_or(scope_text.len());
    let scope_block = if scope_text.is_empty() {
        String::new()
    } else {
        format!("标准范围原文：{}\n", untrusted(&scope_text[..scope_cut]))
    };
    let prompt = format!(
        "{}标准：{}《{}》\n{}报告对象：{}\n\n被规则排除的章节：\n{}\n\n请逐章判断该章节是否实际适用于该报告。\n注意概念间的语义包含关系（如 互感器/电流互感器、GIS/组合电器、油浸式/变压器）。\n只有当你能明确确认章节不覆盖报告涉及的设备/参数时才判不适用；证据不足或不确定时判适用。\n只返回 JSON：\n{{\"verdicts\": [{{\"chapterId\": \"章节号\", \"applies\": true或false, \"reason\": \"简要理由\"}}]}}",
        head("你是标准章节适用性判定引擎。规则引擎基于章节声明范围判定「以下章节不适用于报告」，请逐章复核该结论是否成立。"),
        std_no,
        untrusted(std_name),
        scope_block,
        untrusted(if subject_text.is_empty() { "（未标注）" } else { &subject_text }),
        untrusted(&ch_block)
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "verdicts": {
                "type": "array",
                "description": "与输入章节一一对应",
                "items": {
                    "type": "object",
                    "properties": {
                        "chapterId": {"type": "string", "description": "章节号（与输入一致）"},
                        "applies": {"type": "boolean", "description": "该章节是否实际适用于该报告"},
                        "reason": {"type": "string", "description": "简要理由（1 句）"}
                    },
                    "required": ["chapterId", "applies", "reason"]
                }
            }
        },
        "required": ["verdicts"]
    });
    let out = judgment_call(settings, &prompt, &schema)?;
    let mut map = std::collections::HashMap::new();
    for v in out
        .get("verdicts")
        .and_then(|v| v.as_array())
        .unwrap_or(&Vec::new())
    {
        if let Some(ch_id) = v.get("chapterId").and_then(|v| v.as_str()) {
            if !ch_id.is_empty() {
                map.insert(
                    ch_id.to_string(),
                    json!({
                        "applies": v.get("applies").and_then(|v| v.as_bool()).unwrap_or(false),
                        "reason": v.get("reason").and_then(|v| v.as_str()).unwrap_or("")
                    }),
                );
            }
        }
    }
    Ok(Some(map))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> LlmSettings {
        LlmSettings {
            base_url: "http://127.0.0.1:9".into(), // 不可达：LLM 调用必失败（测韧性）
            api_key: "k".into(),
            model: "m".into(),
            temperature: 0.0,
            enable_thinking: false,
            embedding_base_url: String::new(),
            embedding_api_key: String::new(),
            embedding_model: "e".into(),
            rerank_base_url: String::new(),
            rerank_api_key: String::new(),
            rerank_model: String::new(),
            vector_top_k: 10,
            vector_min_score: 0.5,
        }
    }

    fn cancel() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn three_side_item() -> Value {
        json!({
            "item_id": "RI-1",
            "name": "RI-1",
            "measured_values": [
                { "param": "高压侧 误差", "value": "1.2", "unit": "%" },
                { "param": "低压侧 误差", "value": "1.9", "unit": "%" },
                { "param": "中压侧 误差", "value": "2.5", "unit": "%" }
            ]
        })
    }

    fn base_plan(checks: Value) -> Value {
        json!({
            "mapping_key": "mk1",
            "standard_ref": "SR",
            "report_ref": "RR",
            "plan_source": "llm",
            "checks": checks
        })
    }

    /// 数据异常 check：实例化时已检测，直接报告（无 LLM / 无求值）
    #[test]
    fn execute_anomaly_reports_directly() {
        let plan = base_plan(json!([{
            "id": "c1",
            "check_type": "数据异常",
            "executor": "code",
            "limit_text": "绝缘电阻缺失",
            "spec": { "type": "anomaly", "severity": "error", "anomaly_type": "missing", "cells": [ { "row": "绝缘电阻10min", "value": "/" } ] }
        }]));
        let out = run_execute(
            &settings(),
            &plan,
            &json!({}),
            &json!({}),
            &three_side_item(),
            &cancel(),
        )
        .unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["result"], "fail");
        assert_eq!(out[0]["borderline"], false);
        assert_eq!(out[0]["executor"], "code");
        assert_eq!(out[0]["measured"], json!({ "绝缘电阻10min": "/" }));
        assert_eq!(out[0]["computed"], json!({ "anomaly_type": "missing" }));
        assert_eq!(out[0]["standard_ref"], "SR");
        assert_eq!(out[0]["report_ref"], "RR");
    }

    /// zen 执行器：携带 jdm → zen 求值 → executor=zen
    #[test]
    fn execute_zen_executor() {
        let spec = json!({ "op": "<=", "value": 2.0, "unit": "%", "scope": "all_rows" });
        let jdm = crate::rules::evaluate::compile_jdm(&spec).unwrap();
        let plan = base_plan(json!([{
            "id": "c1",
            "check_type": "限值比对",
            "executor": "code",
            "limit_text": "≤2%",
            "spec": spec,
            "jdm": jdm
        }]));
        let out = run_execute(
            &settings(),
            &plan,
            &json!({}),
            &json!({}),
            &three_side_item(),
            &cancel(),
        )
        .unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["executor"], "zen");
        assert_eq!(out[0]["result"], "fail");
        assert_eq!(out[0]["measured"], json!({ "中压侧 误差": "2.5" }));
        assert!(out[0]["note"]
            .as_str()
            .unwrap()
            .starts_with("zen 规则执行："));
    }

    /// LLM 执行器韧性：LLM 不可达时不 panic，code 结果保留、llm 项缺失
    #[test]
    fn execute_llm_failure_resilient() {
        let spec = json!({ "op": "<=", "value": 2.0, "unit": "%", "scope": "all_rows" });
        let jdm = crate::rules::evaluate::compile_jdm(&spec).unwrap();
        let plan = base_plan(json!([
            { "id": "c1", "check_type": "限值比对", "executor": "code", "limit_text": "≤2%", "spec": spec, "jdm": jdm },
            { "id": "c2", "check_type": "方法检查", "executor": "llm", "limit_text": "按规程" }
        ]));
        let out = run_execute(
            &settings(),
            &plan,
            &json!({}),
            &json!({}),
            &three_side_item(),
            &cancel(),
        )
        .unwrap();
        // 仅 zen code 项产出；llm 项因 LLM 不可达被跳过
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["check_id"], "c1");
        assert_eq!(out[0]["executor"], "zen");
    }

    /// 取消信号：进入节点即取消 → Err
    #[test]
    fn execute_respects_cancel() {
        let plan = base_plan(json!([]));
        let c = Arc::new(AtomicBool::new(true));
        assert!(matches!(
            run_execute(
                &settings(),
                &plan,
                &json!({}),
                &json!({}),
                &three_side_item(),
                &c
            ),
            Err(PipelineError::Cancelled)
        ));
    }
    /// ⑤a 本体复核：无范围原文且双侧标引均空 → Ok(None)（不触发 LLM）
    #[test]
    fn review_ontology_no_input_returns_none() {
        let standard = json!({"standard_no": "GB/T 1094", "standard_name": "变压器"});
        let snapshot = json!({"concepts": [], "properties": []});
        let gate = json!({"reasons": ["本体概念不匹配"]});
        let out = review_ontology_applicability(
            &settings(),
            &standard,
            &snapshot,
            &[],
            &[],
            &gate,
            &cancel(),
        )
        .unwrap();
        assert!(out.is_none());
    }

    /// ⑤a 本体复核：有范围原文 → 触发 LLM（不可达 → Err，非取消）
    #[test]
    fn review_ontology_llm_unreachable() {
        let standard = json!({
            "standard_no": "GB/T 1094", "standard_name": "变压器",
            "scope_metadata": {"scope_text": "适用于油浸式变压器"}
        });
        let snapshot = json!({"concepts": [{"id": "c1", "name": "变压器"}], "properties": []});
        let gate = json!({"reasons": ["本体概念不匹配"]});
        let res = review_ontology_applicability(
            &settings(),
            &standard,
            &snapshot,
            &[json!({"conceptId": "c1"})],
            &[json!({"conceptId": "c2"})],
            &gate,
            &cancel(),
        );
        assert!(res.is_err());
        assert!(!res.unwrap_err().is_cancelled());
    }

    /// ⑤b 章节复核：无排除章节 → Ok(None)（不触发 LLM）
    #[test]
    fn review_chapter_empty_returns_none() {
        let standard = json!({"standard_no": "GB/T 1094", "chapters": []});
        let report = json!({"subject": {}});
        let snapshot = json!({"concepts": []});
        let out =
            review_chapter_exclusions(&settings(), &standard, &report, &[], &snapshot, &cancel())
                .unwrap();
        assert!(out.is_none());
    }

    /// ⑤b 章节复核：有排除章节 → 触发 LLM（不可达 → Err，非取消）
    #[test]
    fn review_chapter_llm_unreachable() {
        let standard = json!({
            "standard_no": "GB/T 1094", "standard_name": "变压器",
            "chapters": [{"chapterId": "7", "title": "试验", "scope": "油浸式", "concepts": [{"conceptId": "c1"}]}]
        });
        let report = json!({"subject": {"equipment": "断路器"}});
        let snapshot = json!({"concepts": [{"id": "c1", "name": "互感器"}]});
        let excluded = vec![json!({"chapterId": "7", "title": "试验", "reason": "概念不匹配"})];
        let res = review_chapter_exclusions(
            &settings(),
            &standard,
            &report,
            &excluded,
            &snapshot,
            &cancel(),
        );
        assert!(res.is_err());
        assert!(!res.unwrap_err().is_cancelled());
    }

    #[test]
    fn find_check_by_limit_matches_plan_limit_text() {
        let pool = vec![
            json!({ "id": "CK-01", "limit_text": "绝缘电阻不应小于300MΩ" }),
            json!({ "id": "CK-02", "limit_text": "应使用双臂电桥法" }),
        ];
        assert_eq!(find_check_by_limit(&pool, "应使用双臂电桥法"), Some(1));
        assert_eq!(find_check_by_limit(&pool, "不存在"), None);
        assert_eq!(find_check_by_limit(&[], "x"), None);
    }
}
