use super::*;
use serde_json::{json, Value};

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn run_verification(
    conn: &rusqlite::Connection,
    settings: &LlmSettings,
    standards: &[Value],
    report: &Value,
    mappings: &[Value],
    unmatched: &Value,
    verification_plans: Option<&Value>,
    cancel: &Arc<AtomicBool>,
    mut on_live: Option<&mut dyn FnMut((Vec<Value>, Vec<Value>))>,
) -> Result<Value, PipelineError> {
    super::super::pipeline::check_cancel(cancel)?;

    // 查找表
    let std_by_id: HashMap<&str, &Value> = standards
        .iter()
        .filter_map(|s| {
            s.get("standard_id")
                .and_then(|v| v.as_str())
                .map(|id| (id, s))
        })
        .collect();
    let item_by_id: HashMap<&str, &Value> = report
        .get("test_items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("item_id").and_then(|v| v.as_str()).map(|id| (id, t)))
                .collect()
        })
        .unwrap_or_default();
    // 条款查找表：stdId#clauseId → clause（含 v19 章节虚拟条款 CH:<章号>）
    let mut clause_by_key: HashMap<String, Value> = HashMap::new();
    for s in standards {
        let std_id = s.get("standard_id").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(clauses) = s.get("clauses").and_then(|v| v.as_array()) {
            for c in clauses {
                let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
                clause_by_key.insert(format!("{std_id}#{cid}"), c.clone());
            }
        }
        if let Some(chs) = s.get("chapters").and_then(|v| v.as_array()) {
            for ch in chs {
                let ch_id = ch.get("chapterId").and_then(|v| v.as_str()).unwrap_or("");
                let vcid = format!("CH:{ch_id}");
                let key = format!("{std_id}#{vcid}");
                clause_by_key.entry(key).or_insert_with(|| {
                    json!({
                        "clause_id": vcid,
                        "title": ch.get("title").and_then(|v| v.as_str()).unwrap_or(ch_id),
                        "_isChapterVirtual": true
                    })
                });
            }
        }
    }

    // v21: 预实例化检验方案（匹配阶段生成，落 DB）：mapping_key#item_id → plan
    let mut pre_plan_by_key: HashMap<String, &Value> = HashMap::new();
    if let Some(plans) = verification_plans.and_then(|v| v.as_array()) {
        for p in plans {
            if p.get("status").and_then(|v| v.as_str()) == Some("pending")
                && p.get("checks").is_some()
            {
                let mk = p.get("mapping_key").and_then(|v| v.as_str()).unwrap_or("");
                let iid = p.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
                pre_plan_by_key.insert(format!("{mk}#{iid}"), p);
            }
        }
    }
    // planChecks：任务 + 无实测值预检（pending）
    let mut tasks: Vec<Value> = Vec::new();
    let mut pre_checks: Vec<Value> = Vec::new();
    let mut pre_done_keys: Vec<String> = Vec::new();
    for m in mappings {
        let std_id = m["standard_ref"]["standard_id"].as_str().unwrap_or("");
        let clause_id = m["standard_ref"]["clause_id"].as_str().unwrap_or("");
        let key = format!("{std_id}#{clause_id}");
        let (Some(clause), Some(standard)) = (clause_by_key.get(&key), std_by_id.get(std_id))
        else {
            continue;
        };
        let item_id = m["report_ref"]["item_id"].as_str().unwrap_or("");
        let Some(item) = item_by_id.get(item_id) else {
            continue;
        };
        // 预实例化 plan → 直接使用（跳过 LLM）
        if let Some(p) = pre_plan_by_key.get(&format!("{key}#{item_id}")) {
            let checks = p
                .get("checks")
                .and_then(|v| v.as_str())
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Array(vec![]));
            tasks.push(json!({
                "standard": standard,
                "clause": clause,
                "item": item,
                "mapping_key": key,
                "data_profile": p.get("data_profile").cloned().unwrap_or_else(|| profile_item(item)),
                "_prePlan": {
                    "plan_id": p.get("plan_id").cloned().unwrap_or(Value::Null),
                    "checks": checks,
                    "plan_source": p.get("plan_source").cloned().unwrap_or(Value::Null)
                }
            }));
            continue;
        }
        // 数据就位检查：无实测值 且 有数值限值 → 限值比对必然 pending
        let has_measured = item
            .get("measured_values")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());
        let limits = clause
            .get("test_requirement")
            .and_then(|tr| tr.get("limits"))
            .and_then(|v| v.as_array());
        let has_numeric_limits = limits.is_some_and(|a| {
            a.iter()
                .any(|l| l.get("type").and_then(|v| v.as_str()) == Some("threshold"))
        });
        if !has_measured && has_numeric_limits {
            let limit = limits
                .and_then(|a| {
                    a.iter()
                        .find(|l| l.get("type").and_then(|v| v.as_str()) == Some("threshold"))
                })
                .and_then(|l| l.get("accept_criteria"))
                .cloned()
                .unwrap_or(Value::Null);
            let report_ref = item
                .get("section_ref")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| {
                    format!(
                        "报告 {} 节{}",
                        s,
                        item.get("page_no")
                            .and_then(|v| v.as_u64())
                            .map(|p| format!(" P.{p}"))
                            .unwrap_or_default()
                    )
                });
            pre_checks.push(json!({
                "report_item_id": item_id,
                "mapping_key": key,
                "check_type": "限值比对",
                "result": "pending",
                "borderline": false,
                "measured": {},
                "limit": limit,
                "note": "报告未提供实测值，无法执行限值比对",
                "standard_ref": format!("{} {}", standard.get("standard_no").and_then(|v| v.as_str()).unwrap_or(""), clause_id),
                "report_ref": report_ref
            }));
            pre_done_keys.push(key);
            continue;
        }
        tasks.push(json!({
            "standard": standard,
            "clause": clause,
            "item": item,
            "mapping_key": key,
            "data_profile": profile_item(item)
        }));
    }
    // 必检缺失（供内部逻辑检查）
    let missing: Vec<Value> = unmatched
        .get("standard_clauses_without_match")
        .and_then(|v| v.as_array())
        .unwrap_or(&Vec::new())
        .iter()
        .filter(|u| {
            let sid = u.get("standard_id").and_then(|v| v.as_str()).unwrap_or("");
            let cid = u.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            let c = clause_by_key.get(&format!("{sid}#{cid}"));
            c.is_some_and(|c| {
                c.get("requirement_type").and_then(|v| v.as_str()) == Some("mandatory")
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
        .collect();

    // 实时披露：预检（无实测值 → pending）
    let mut checks: Vec<Value> = pre_checks.clone();
    let mut done_keys: HashSet<String> = pre_done_keys.iter().cloned().collect();
    if let Some(cb) = on_live.as_mut() {
        let matrix = build_matrix(
            standards,
            report,
            mappings,
            &checks,
            unmatched,
            Some(&done_keys),
        );
        cb((matrix, checks.clone()));
    }

    // planLimits（逐任务 fan-out）
    let mut plans: Vec<Value> = Vec::new();
    for t in &tasks {
        super::super::pipeline::check_cancel(cancel)?;
        let standard = &t["standard"];
        let clause = &t["clause"];
        let item = &t["item"];
        let mapping_key = t["mapping_key"].as_str().unwrap_or("");
        let mut plan = if let Some(pre) = t.get("_prePlan") {
            // 预实例化 plan：补齐 execute 所需字段（mapping_key/item_id/standard_ref/report_ref）
            let report_ref = item
                .get("section_ref")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| {
                    format!(
                        "报告 {} 节{}",
                        s,
                        item.get("page_no")
                            .and_then(|v| v.as_u64())
                            .map(|p| format!(" P.{p}"))
                            .unwrap_or_default()
                    )
                });
            json!({
                "mapping_key": mapping_key,
                "item_id": item.get("item_id").cloned().unwrap_or(Value::Null),
                "standard_ref": format!("{} {}", standard.get("standard_no").and_then(|v| v.as_str()).unwrap_or(""), clause.get("clause_id").and_then(|v| v.as_str()).unwrap_or("")),
                "report_ref": report_ref,
                "checks": pre.get("checks").cloned().unwrap_or(Value::Array(vec![])),
                "plan_confidence": "high",
                "_plan_id": pre.get("plan_id").cloned().unwrap_or(Value::Null),
                "plan_source": pre.get("plan_source").cloned().unwrap_or(Value::Null)
            })
        } else {
            build_check_plan(conn, settings, standard, clause, item, mapping_key, cancel)?
        };
        // 已认证条目优先于模板与 LLM 解读（CHECKPOINT_PANEL_DESIGN 切片 4）
        super::super::check_plan_edits::apply_edits(conn, standard, &mut plan);
        plans.push(plan);
    }
    // execute（逐方案 fan-out）
    for p in &plans {
        super::super::pipeline::check_cancel(cancel)?;
        let mapping_key = p["mapping_key"].as_str().unwrap_or("");
        let standard_id = mapping_key.split('#').next().unwrap_or("");
        let (Some(standard), Some(clause)) =
            (std_by_id.get(standard_id), clause_by_key.get(mapping_key))
        else {
            continue;
        };
        let item_id = p["item_id"].as_str().unwrap_or("");
        let Some(item) = item_by_id.get(item_id) else {
            continue;
        };
        let cs = run_execute(settings, p, standard, clause, item, cancel)?;
        checks.extend(cs);
        done_keys.insert(mapping_key.to_string());
        if let Some(cb) = on_live.as_mut() {
            let matrix = build_matrix(
                standards,
                report,
                mappings,
                &checks,
                unmatched,
                Some(&done_keys),
            );
            cb((matrix, checks.clone()));
        }
    }

    // consistencyCheck（LLM）
    let aligned_nos: Vec<String> = standards
        .iter()
        .map(|s| {
            s.get("standard_no")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let internal_logic =
        run_consistency(settings, report, &checks, &missing, &aligned_nos, cancel)?;

    // matrixBuild（纯代码）
    let matrix = build_matrix(standards, report, mappings, &checks, unmatched, None);

    // summarize（LLM）
    let verification = assemble_verification(
        standards,
        report,
        mappings,
        &checks,
        unmatched,
        Some(&internal_logic),
    );
    let domain = standards
        .first()
        .and_then(|s| s.get("domain"))
        .and_then(|v| v.as_str());
    let summary = run_summarize(
        settings,
        report,
        standards,
        &matrix,
        &verification,
        domain,
        cancel,
    )?;

    // finalize
    let verification = assemble_verification(
        standards,
        report,
        mappings,
        &checks,
        unmatched,
        Some(&internal_logic),
    );
    let mand: Vec<&Value> = matrix
        .iter()
        .filter(|r| r.get("requirement_type").and_then(|v| v.as_str()) == Some("mandatory"))
        .collect();
    let summary_final = json!({
        "overall_conclusion": summary.get("overall_conclusion").cloned().unwrap_or(Value::Null),
        "confidence": summary.get("confidence").cloned().unwrap_or(Value::Null),
        "standards_count": standards.len(),
        "mandatory_total": mand.len(),
        "mandatory_satisfied": mand.iter().filter(|r| r.get("status").and_then(|v| v.as_str()) == Some("green")).count(),
        "mandatory_missing": mand.iter().filter(|r| r.get("status").and_then(|v| v.as_str()) == Some("red")).count(),
        "conditional_pending": matrix.iter().filter(|r| r.get("requirement_type").and_then(|v| v.as_str()) == Some("conditional") && r.get("status").and_then(|v| v.as_str()) == Some("yellow")).count(),
        "optional_total": matrix.iter().filter(|r| r.get("requirement_type").and_then(|v| v.as_str()) == Some("optional")).count(),
        "optional_covered": matrix.iter().filter(|r| r.get("requirement_type").and_then(|v| v.as_str()) == Some("optional") && r.get("status").and_then(|v| v.as_str()) == Some("green")).count()
    });
    let evidence_chains: Vec<Value> = summary
        .get("evidence_chains")
        .and_then(|v| v.as_array())
        .unwrap_or(&Vec::new())
        .iter()
        .enumerate()
        .map(|(i, e)| {
            json!({
                "id": format!("EV-{:03}", i + 1),
                "clause": e.get("clause").cloned().unwrap_or(Value::Null),
                "report_item": e.get("report_item").cloned().unwrap_or(Value::Null),
                "finding": e.get("finding").cloned().unwrap_or(Value::Null),
                "standard_location": Value::Null,
                "report_location": Value::Null
            })
        })
        .collect();
    Ok(json!({
        "verification": verification,
        "output": {
            "traffic_light_matrix": matrix,
            "summary": summary_final,
            "evidence_chains": evidence_chains
        },
        "check_plans": plans
    }))
}

/// 构建条款向量候选（C5 增强）：为可测条款批量生成查询向量（title + keywords），
/// 在 report_item 向量库检索语义相近检测项，返回 clause_id → [item_id]。
/// 与 JS matchingGraph.js 的 clauseVecs + vectorSearch 对齐。
/// embedding 不可用 / 检索失败 / 维度不符时静默降级（返回空 map → 仅规则/概念候选）。
pub fn build_clause_vector_hits(
    conn: &Connection,
    settings: &LlmSettings,
    standard: &Value,
) -> HashMap<String, Vec<String>> {
    let mut hits: HashMap<String, Vec<String>> = HashMap::new();
    // 1. 收集可测条款 + 查询文本（title + keywords）
    let clauses: Vec<&Value> = standard
        .get("clauses")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|c| {
                    c.get("is_testable_item")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    if clauses.is_empty() {
        return hits;
    }
    let texts: Vec<String> = clauses
        .iter()
        .map(|c| {
            let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let keywords = c
                .get("keywords")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|k| k.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            format!("{} {}", title, keywords).trim().to_string()
        })
        .collect();

    // 2. 批量生成嵌入（≤20/批，与 generate_embeddings 一致）
    let mut vecs: Vec<Vec<f32>> = Vec::new();
    for chunk in texts.chunks(20) {
        let chunk_texts: Vec<String> = chunk.to_vec();
        match crate::import::llm::embed_batch(settings, &chunk_texts) {
            Ok(v) => vecs.extend(v),
            Err(e) => {
                // embedding 不可用（未配置/未启动）→ 静默降级为纯关键词/概念候选
                eprintln!("[alignment] 向量候选降级（embedding 不可用）: {}", e);
                return hits;
            }
        }
    }

    // 3. 逐条款检索 report_item 库（ref_id 形如 "report_no#item_id"，取 # 后段映射回检测项）
    for (i, c) in clauses.iter().enumerate() {
        let clause_id = c
            .get("clause_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if clause_id.is_empty() {
            continue;
        }
        let query = match vecs.get(i) {
            Some(v) if !v.is_empty() => v.clone(),
            _ => continue,
        };
        let results = match crate::db::vectors::vector_search_conn(
            conn,
            "report_item".to_string(),
            query,
            settings.vector_top_k,
        ) {
            Ok(r) => r,
            Err(_) => continue, // 检索失败静默降级
        };
        let mut item_ids: Vec<String> = Vec::new();
        for r in results {
            let score = r.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0);
            if score < settings.vector_min_score {
                continue;
            }
            let ref_id = r.get("ref_id").and_then(|v| v.as_str()).unwrap_or("");
            let item_id = ref_id.split('#').next_back().unwrap_or("");
            if !item_id.is_empty() {
                item_ids.push(item_id.to_string());
            }
        }
        if !item_ids.is_empty() {
            hits.insert(clause_id, item_ids);
        }
    }
    hits
}

/// 处理单次 run_matching 结果：累积 mappings + unmatched（章节循环 / 单次匹配共用）
pub fn process_match_result(
    result: &Value,
    std_id: &str,
    mappings: &mut Vec<Value>,
    unmatched: &mut Value,
) {
    let ms = result
        .get("mappings")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let um = result.get("unmatched").cloned().unwrap_or(Value::Null);
    mappings.extend(ms);
    if let Some(arr) = um
        .get("standard_clauses_without_match")
        .and_then(|v| v.as_array())
    {
        for u in arr {
            unmatched["standard_clauses_without_match"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "standard_id": std_id,
                    "clause_id": u.get("clause_id").cloned().unwrap_or(Value::Null),
                    "reason": u.get("reason").cloned().unwrap_or(Value::Null)
                }));
        }
    }
    if unmatched["report_items_without_match"]
        .as_array()
        .map(|a| a.is_empty())
        .unwrap_or(true)
    {
        if let Some(arr) = um
            .get("report_items_without_match")
            .and_then(|v| v.as_array())
        {
            unmatched["report_items_without_match"] = json!(arr);
        }
    }
}

/// 章节排序键：数字章节在前（按数字升序），非数字章节在后（按字典序）——与 JS chOrder 排序一致
pub fn chapter_sort_key(ch_id: &str) -> (i64, String) {
    match ch_id.parse::<i64>() {
        Ok(n) => (n, String::new()),
        Err(_) => (i64::MAX, ch_id.to_string()),
    }
}
