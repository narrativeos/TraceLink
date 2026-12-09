// ============================================================================
// mappings + unmatched 组装（P5-C2d，纯函数，无 LLM/DB 依赖）
// ----------------------------------------------------------------------------
// 移植自前端 graphs/matchingGraph.js assembleMatching + unmatchedReason
// （finalize 节点与逐条实时披露共用；语义逐行对齐，镜像 tests/test-live-disclosure.mjs）。
// 关键语义：
//   - 有效判定 eff：judgments 先入、reviewed 覆盖（Map set 已存在键保原插入位）
//   - match_evidence 键序 = JS 对象字面量插入序（serde_json preserve_order 对齐）
//   - live=true：只把「match 节点已完成」的条款计入未匹配，仍在匹配中的不计
// ============================================================================
use serde_json::{json, Map, Value};

/// 未匹配原因（按 requirement_type；与 JS unmatchedReason 逐行对齐）
pub fn unmatched_reason(clause: &Value) -> String {
    match clause.get("requirement_type").and_then(|v| v.as_str()) {
        Some("mandatory") => "必检项缺失：报告未检出".to_string(),
        Some("conditional") => match clause.get("trigger_condition").and_then(|v| v.as_str()) {
            Some(tc) if !tc.is_empty() => format!("条件项待确认：{}", tc),
            _ => "条件项未进行".to_string(),
        },
        _ => "可选项未进行".to_string(),
    }
}

/// 组装 mappings + unmatched（纯函数：state → { mappings, unmatched }）
/// live=true：只把「match 节点已完成」的条款计入未匹配，仍在匹配中的条款不计
#[allow(clippy::too_many_arguments)]
pub fn assemble_matching(
    standard: &Value,
    report: &Value,
    pairs: &[Value],
    skipped: &[Value],
    judgments: &[Value],
    reviewed: &[Value],
    completed: &[String],
    item_source: Option<&Map<String, Value>>,
    live: bool,
) -> Value {
    let item_by_id: std::collections::HashMap<&str, &Value> = report
        .get("test_items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("item_id").and_then(|v| v.as_str()).map(|id| (id, t)))
                .collect()
        })
        .unwrap_or_default();
    let clause_by_id: std::collections::HashMap<&str, &Value> = standard
        .get("clauses")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    c.get("clause_id")
                        .and_then(|v| v.as_str())
                        .map(|id| (id, c))
                })
                .collect()
        })
        .unwrap_or_default();

    // 有效判定：复核结果覆盖初判（已存在键保原插入位，与 JS Map.set 一致）
    let mut eff: Map<String, Value> = Map::new();
    for j in judgments {
        let key = format!(
            "{}#{}",
            j.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
            j.get("item_id").and_then(|v| v.as_str()).unwrap_or("")
        );
        eff.insert(key, j.clone());
    }
    for j in reviewed {
        let key = format!(
            "{}#{}",
            j.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
            j.get("item_id").and_then(|v| v.as_str()).unwrap_or("")
        );
        eff.insert(key, j.clone());
    }

    // 跨条款冲突：同一报告项被 ≥2 条条款命中（可能误配，标记供人工关注）
    let mut item_hit_count: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    for j in eff.values() {
        if j.get("matched").and_then(|v| v.as_bool()) == Some(true) {
            let id = j.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
            *item_hit_count.entry(id).or_insert(0) += 1;
        }
    }

    // P4c P1 适用性来源（条款级）：clause_id → string/ontology/both（同键后者覆盖，与 JS Map 一致）
    let mut clause_applicability: std::collections::HashMap<&str, &Value> =
        std::collections::HashMap::new();
    for p in pairs {
        if let Some(cid) = p
            .get("clause")
            .and_then(|c| c.get("clause_id"))
            .and_then(|v| v.as_str())
        {
            clause_applicability.insert(cid, &p["applicability"]);
        }
    }

    let mut mappings: Vec<Value> = Vec::new();
    let mut matched_clause_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut matched_item_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for j in eff.values() {
        if j.get("matched").and_then(|v| v.as_bool()) != Some(true) {
            continue;
        }
        let Some(clause_id) = j.get("clause_id").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(item_id) = j.get("item_id").and_then(|v| v.as_str()) else {
            continue;
        };
        if !clause_by_id.contains_key(clause_id) || !item_by_id.contains_key(item_id) {
            continue;
        }
        matched_clause_ids.insert(clause_id);
        matched_item_ids.insert(item_id);

        // match_evidence 键序对齐 JS 对象字面量：name_similarity → keyword_overlap
        // → [applicability] → [candidate_source] → [conflict]
        let mut evidence = Map::new();
        evidence.insert(
            "name_similarity".into(),
            j.get("name_similarity").cloned().unwrap_or(Value::Null),
        );
        evidence.insert(
            "keyword_overlap".into(),
            j.get("keyword_overlap").cloned().unwrap_or(Value::Null),
        );
        if let Some(app) = clause_applicability.get(clause_id) {
            if !app.is_null() {
                evidence.insert("applicability".into(), (*app).clone());
            }
        }
        let src_key = format!("{}#{}", clause_id, item_id);
        if let Some(src) = item_source.and_then(|m| m.get(&src_key)) {
            evidence.insert("candidate_source".into(), src.clone());
        }
        if item_hit_count.get(item_id).copied().unwrap_or(0) > 1 {
            evidence.insert("conflict".into(), json!(true));
        }

        mappings.push(json!({
            "standard_ref": {
                "standard_id": standard.get("standard_id").cloned().unwrap_or(Value::Null),
                "clause_id": clause_id
            },
            "report_ref": { "item_id": item_id },
            "match_type": j.get("match_type").and_then(|v| v.as_str()).unwrap_or("semantic"),
            "similarity_score": j.get("similarity_score").cloned().unwrap_or(Value::Null),
            "confidence": j.get("confidence").cloned().unwrap_or(Value::Null),
            "match_evidence": Value::Object(evidence),
            "review": {
                "status": if j.get("confidence").and_then(|v| v.as_str()) == Some("low") { "pending" } else { "confirmed" },
                "reviewer": null,
                "reviewed_at": null
            }
        }));
    }

    // 未匹配标准条款：预筛跳过 + 有候选但全部判不匹配
    let completed_set: std::collections::HashSet<&str> =
        completed.iter().map(|s| s.as_str()).collect();
    let mut standard_clauses_without_match: Vec<Value> = skipped.to_vec();
    for p in pairs {
        let Some(clause) = p.get("clause") else {
            continue;
        };
        let Some(clause_id) = clause.get("clause_id").and_then(|v| v.as_str()) else {
            continue;
        };
        if live && !completed_set.contains(clause_id) {
            continue; // 仍在匹配中，不算未匹配
        }
        if !matched_clause_ids.contains(clause_id) {
            standard_clauses_without_match.push(json!({
                "clause_id": clause_id,
                "reason": unmatched_reason(clause)
            }));
        }
    }

    // 未匹配报告项
    let mut report_items_without_match: Vec<Value> = Vec::new();
    for t in report
        .get("test_items")
        .and_then(|v| v.as_array())
        .unwrap_or(&Vec::new())
    {
        let Some(item_id) = t.get("item_id").and_then(|v| v.as_str()) else {
            continue;
        };
        if !matched_item_ids.contains(item_id) {
            report_items_without_match.push(json!({
                "item_id": item_id,
                "reason": "未匹配到标准条款（超范围/自创项目排查）"
            }));
        }
    }

    json!({
        "mappings": mappings,
        "unmatched": {
            "standard_clauses_without_match": standard_clauses_without_match,
            "report_items_without_match": report_items_without_match
        }
    })
}

// ============================================================================
// verification 层组装（P5-C3d，纯函数）
// ----------------------------------------------------------------------------
// 移植自前端 graphs/verificationGraph.js assembleVerification
// （summarize / finalize 节点共用）。
// ============================================================================

/// 组装 verification 层：standard_to_report（缺失/失败）+ report_to_standard（checks/内部逻辑）
///
/// 与 JS assembleVerification 逐行对齐：
///   - pick(type)：unmatched 中 requirement_type 匹配且 reason 非「不适用」前缀的条款
///   - failed：mappings 中首个 result=fail 的 check（reason 取 note/limit/「超标」）
///   - checks：剥离 mapping_key 字段
pub fn assemble_verification(
    standards: &[Value],
    _report: &Value,
    mappings: &[Value],
    checks: &[Value],
    unmatched: &Value,
    internal_logic: Option<&Value>,
) -> Value {
    // clause_id → clause（跨标准，键 standard_id#clause_id）
    let mut clause_by_key: std::collections::HashMap<String, &Value> =
        std::collections::HashMap::new();
    for s in standards {
        if let Some(clauses) = s.get("clauses").and_then(|v| v.as_array()) {
            for c in clauses {
                let key = format!(
                    "{}#{}",
                    s.get("standard_id").and_then(|v| v.as_str()).unwrap_or(""),
                    c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("")
                );
                clause_by_key.insert(key, c);
            }
        }
    }
    let unmatched_list = unmatched
        .get("standard_clauses_without_match")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let pick = |type_: &str| -> Vec<Value> {
        unmatched_list
            .iter()
            .filter(|u| {
                let key = format!(
                    "{}#{}",
                    u.get("standard_id").and_then(|v| v.as_str()).unwrap_or(""),
                    u.get("clause_id").and_then(|v| v.as_str()).unwrap_or("")
                );
                clause_by_key.get(&key).is_some_and(|c| {
                    c.get("requirement_type").and_then(|v| v.as_str()) == Some(type_)
                }) && !u
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .starts_with("不适用")
            })
            .map(|u| {
                json!({
                    "standard_id": u.get("standard_id").cloned().unwrap_or(Value::Null),
                    "clause_id": u.get("clause_id").cloned().unwrap_or(Value::Null),
                    "reason": u.get("reason").cloned().unwrap_or(Value::Null)
                })
            })
            .collect()
    };

    // failed：每条 mapping 找首个 result=fail 的 check
    let failed: Vec<Value> = mappings
        .iter()
        .filter_map(|m| {
            let key = format!(
                "{}#{}",
                m["standard_ref"]["standard_id"].as_str().unwrap_or(""),
                m["standard_ref"]["clause_id"].as_str().unwrap_or("")
            );
            checks
                .iter()
                .find(|c| c.get("mapping_key").and_then(|v| v.as_str()) == Some(key.as_str()) && c.get("result").and_then(|v| v.as_str()) == Some("fail"))
                .map(|fail| {
                    json!({
                        "standard_id": m["standard_ref"]["standard_id"],
                        "clause_id": m["standard_ref"]["clause_id"],
                        "reason": fail.get("note").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
                            .or_else(|| fail.get("limit").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
                            .unwrap_or("超标")
                    })
                })
        })
        .collect();

    // checks：剥离 mapping_key（JS `({ mapping_key, ...c }) => c`）
    let checks_out: Vec<Value> = checks
        .iter()
        .map(|c| {
            let mut obj = Map::new();
            for (k, v) in c.as_object().unwrap_or(&Map::new()) {
                if k != "mapping_key" {
                    obj.insert(k.clone(), v.clone());
                }
            }
            Value::Object(obj)
        })
        .collect();

    let internal_logic = internal_logic.cloned().unwrap_or(json!({
        "conclusion_vs_data": { "status": "consistent", "note": "未执行" },
        "declared_vs_actual": { "status": "consistent", "note": "未执行" },
        "front_vs_back": { "status": "consistent", "note": "未执行" }
    }));

    json!({
        "standard_to_report": {
            "mandatory_items": { "missing": pick("mandatory"), "failed": failed },
            "conditional_items": { "triggered_but_missing": [], "pending_condition_confirm": pick("conditional") },
            "optional_items": { "not_performed": pick("optional") }
        },
        "report_to_standard": {
            "checks": checks_out,
            "internal_logic": internal_logic
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard() -> Value {
        json!({
            "standard_id": "STD-A",
            "standard_no": "GB A-2024",
            "clauses": [
                { "clause_id": "5.1", "title": "绝缘电阻", "requirement_type": "mandatory" },
                { "clause_id": "5.2", "title": "绕组变形", "requirement_type": "optional" },
                { "clause_id": "5.3", "title": "局部放电", "requirement_type": "conditional" }
            ]
        })
    }

    fn report() -> Value {
        json!({
            "test_items": [
                { "item_id": "T1", "name": "绝缘电阻测试" },
                { "item_id": "T2", "name": "绕组变形测试" }
            ]
        })
    }

    fn pairs_of(std: &Value) -> Vec<Value> {
        std["clauses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| json!({ "clause": c }))
            .collect()
    }

    fn j51() -> Value {
        json!({ "clause_id": "5.1", "item_id": "T1", "matched": true, "confidence": "high" })
    }

    /// 1a. live：5.1 完成（matched），5.2/5.3 仍在匹配 → 不计未匹配
    #[test]
    fn live_completed_only() {
        let (std, rep) = (standard(), report());
        let r = assemble_matching(
            &std,
            &rep,
            &pairs_of(&std),
            &[],
            &[j51()],
            &[],
            &["5.1".to_string()],
            None,
            true,
        );
        assert_eq!(
            r["mappings"].as_array().unwrap().len(),
            1,
            "live: 5.1 应产生 1 条映射"
        );
        assert_eq!(
            r["unmatched"]["standard_clauses_without_match"]
                .as_array()
                .unwrap()
                .len(),
            0,
            "live: 未完成条款不算未匹配"
        );
    }

    /// 1b. live：5.2 完成但无判定 → 计入未匹配；5.3 仍未完成
    #[test]
    fn live_completed_unmatched() {
        let (std, rep) = (standard(), report());
        let r = assemble_matching(
            &std,
            &rep,
            &pairs_of(&std),
            &[],
            &[j51()],
            &[],
            &["5.1".to_string(), "5.2".to_string()],
            None,
            true,
        );
        let un = r["unmatched"]["standard_clauses_without_match"]
            .as_array()
            .unwrap();
        assert_eq!(un.len(), 1, "live: 5.2 完成无匹配 → 未匹配");
        assert_eq!(un[0]["clause_id"], "5.2");
        assert_eq!(un[0]["reason"], "可选项未进行");
    }

    /// 1c. live：5.3 初判低置信 matched，review 翻转为 unmatched → 映射消失、计入未匹配
    #[test]
    fn live_review_overrides() {
        let (std, rep) = (standard(), report());
        let judgments = vec![
            j51(),
            json!({ "clause_id": "5.3", "item_id": "T2", "matched": true, "confidence": "low" }),
        ];
        let reviewed = vec![json!({ "clause_id": "5.3", "item_id": "T2", "matched": false })];
        let r = assemble_matching(
            &std,
            &rep,
            &pairs_of(&std),
            &[],
            &judgments,
            &reviewed,
            &["5.1".to_string(), "5.2".to_string(), "5.3".to_string()],
            None,
            true,
        );
        assert_eq!(
            r["mappings"].as_array().unwrap().len(),
            1,
            "live: review 覆盖初判，5.3 映射消失"
        );
        let ids: Vec<&str> = r["unmatched"]["standard_clauses_without_match"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u["clause_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["5.2", "5.3"], "live: 5.2/5.3 均未匹配");
    }

    /// 1d. 非 live（finalize）：不依赖 completed，全部 pairs 参与判定
    #[test]
    fn finalize_all_pairs() {
        let (std, rep) = (standard(), report());
        let r = assemble_matching(
            &std,
            &rep,
            &pairs_of(&std),
            &[],
            &[j51()],
            &[],
            &[],
            None,
            false,
        );
        assert_eq!(
            r["unmatched"]["standard_clauses_without_match"]
                .as_array()
                .unwrap()
                .len(),
            2,
            "finalize: 5.2/5.3 均计未匹配"
        );
    }

    /// 1e. skipped（预筛不适用）始终计入未匹配
    #[test]
    fn skipped_always_unmatched() {
        let (std, rep) = (standard(), report());
        let skipped = vec![json!({ "clause_id": "5.3", "reason": "不适用：电压等级不符" })];
        let r = assemble_matching(
            &std,
            &rep,
            &pairs_of(&std),
            &skipped,
            &[j51()],
            &[],
            &["5.1".to_string()],
            None,
            true,
        );
        let un = r["unmatched"]["standard_clauses_without_match"]
            .as_array()
            .unwrap();
        assert!(
            un.iter().any(|u| u["clause_id"] == "5.3"),
            "skipped 条款立即计入未匹配"
        );
        assert_eq!(
            un[0]["reason"], "不适用：电压等级不符",
            "skipped 保留原 reason"
        );
    }

    /// 跨条款冲突 + 适用性来源 + 候选来源 + 低置信 review 状态
    #[test]
    fn evidence_fields() {
        let (std, rep) = (standard(), report());
        let pairs = vec![
            json!({ "clause": std["clauses"][0], "applicability": "ontology" }),
            json!({ "clause": std["clauses"][1], "applicability": "string" }),
        ];
        let judgments = vec![
            json!({ "clause_id": "5.1", "item_id": "T1", "matched": true, "confidence": "low",
                    "name_similarity": 0.9, "keyword_overlap": 2 }),
            json!({ "clause_id": "5.2", "item_id": "T1", "matched": true, "confidence": "high" }),
        ];
        let mut item_source = Map::new();
        item_source.insert(
            "5.1#T1".to_string(),
            json!({ "keyword": true, "concept": true }),
        );
        let r = assemble_matching(
            &std,
            &rep,
            &pairs,
            &[],
            &judgments,
            &[],
            &["5.1".to_string(), "5.2".to_string()],
            Some(&item_source),
            true,
        );
        let mappings = r["mappings"].as_array().unwrap();
        assert_eq!(mappings.len(), 2);
        // 5.1：低置信 → review pending；applicability/candidate_source 存在
        let m1 = &mappings[0];
        assert_eq!(m1["review"]["status"], "pending");
        assert_eq!(m1["match_evidence"]["applicability"], "ontology");
        assert_eq!(m1["match_evidence"]["candidate_source"]["keyword"], true);
        // T1 被两条条款命中 → 均标 conflict
        assert_eq!(m1["match_evidence"]["conflict"], true);
        assert_eq!(mappings[1]["match_evidence"]["conflict"], true);
        assert_eq!(mappings[1]["review"]["status"], "confirmed");
        // match_type 缺省 semantic
        assert_eq!(m1["match_type"], "semantic");
        // 未匹配报告项：T2 未被任何条款命中
        let items = r["unmatched"]["report_items_without_match"]
            .as_array()
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["item_id"], "T2");
    }

    /// 未匹配报告项 + 未匹配原因（mandatory/conditional）
    #[test]
    fn unmatched_reasons() {
        let (std, rep) = (standard(), report());
        let r = assemble_matching(&std, &rep, &pairs_of(&std), &[], &[], &[], &[], None, false);
        let un = r["unmatched"]["standard_clauses_without_match"]
            .as_array()
            .unwrap();
        assert_eq!(un[0]["reason"], "必检项缺失：报告未检出");
        assert_eq!(un[2]["reason"], "条件项未进行");
        let items = r["unmatched"]["report_items_without_match"]
            .as_array()
            .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["item_id"], "T1");
        assert_eq!(
            items[0]["reason"],
            "未匹配到标准条款（超范围/自创项目排查）"
        );
    }

    /// 条件项带 trigger_condition → 「条件项待确认：<条件>」
    #[test]
    fn unmatched_reason_conditional_trigger() {
        assert_eq!(
            unmatched_reason(
                &json!({ "requirement_type": "conditional", "trigger_condition": "容量≥63MVA" })
            ),
            "条件项待确认：容量≥63MVA"
        );
        assert_eq!(
            unmatched_reason(&json!({ "requirement_type": "conditional" })),
            "条件项未进行"
        );
        assert_eq!(unmatched_reason(&json!({})), "可选项未进行");
    }
}
