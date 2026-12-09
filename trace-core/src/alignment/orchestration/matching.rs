use super::*;
use serde_json::{json, Value};

#[allow(clippy::too_many_arguments)]
pub fn run_matching(
    settings: &LlmSettings,
    standard: &Value,
    report: &Value,
    clause_vector_hits: &HashMap<String, Vec<String>>,
    concept_index: Option<&ConceptIndex>,
    concept_vector_index: Option<&HashMap<String, Vec<f64>>>,
    negative_item_ids: &HashMap<String, HashSet<String>>,
    cancel: &Arc<AtomicBool>,
    mut on_live: Option<&mut dyn FnMut(Value)>,
) -> Result<Value, PipelineError> {
    super::super::pipeline::check_cancel(cancel)?;

    // 1. prefilter（纯代码）
    let pre = prefilter(&PrefilterInput {
        standard,
        report,
        clause_vector_hits,
        concept_index,
        concept_vector_index,
        negative_item_ids,
    });
    let pairs = pre.pairs;
    let skipped = pre.skipped;
    let item_source = pre.item_source;

    // 章节查找表：chapterId → chapter（chapterCtx 用）
    let ch_map: HashMap<&str, &Value> = standard
        .get("chapters")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    c.get("chapterId")
                        .and_then(|v| v.as_str())
                        .map(|id| (id, c))
                })
                .collect()
        })
        .unwrap_or_default();

    let mut judgments: Vec<Value> = Vec::new();
    let mut completed: Vec<String> = Vec::new();

    // 2. match（逐条款 fan-out）
    for p in &pairs {
        super::super::pipeline::check_cancel(cancel)?;
        let clause = p.get("clause").cloned().unwrap_or(Value::Null);
        let clause_id = clause
            .get("clause_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let mut cands: Vec<Value> = p
            .get("candidates")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let concept_ctx = p.get("conceptCtx").cloned();
        // P6: concept-matched 高置信 ID 列表（LLM prompt 标记用）
        let concept_matched_ids: Vec<String> = p
            .get("conceptMatchedIds")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        // chapterCtx：deriveChapterId → chMap（JS 条件边构建逻辑）
        let chapter_ctx: Option<Value> = derive_chapter_id(clause_id)
            .and_then(|ch_id| ch_map.get(ch_id.as_str()).cloned())
            .map(|ch| {
                json!({
                    "title": ch.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                    "scope": ch.get("scope").cloned().unwrap_or(Value::Null)
                })
            });
        // P6 Step 5: LLM 降级为兜底——全 concept-matched 条款跳过 LLM（确定性命中）
        let all_concept_matched = !cands.is_empty()
            && cands.iter().all(|c| {
                c.get("item_id")
                    .and_then(|v| v.as_str())
                    .map(|id| concept_matched_ids.iter().any(|m| m == id))
                    .unwrap_or(false)
            });
        let js: Vec<Value> = if all_concept_matched {
            // 确定性命中：直接生成高置信判定（跳过 LLM，省调用 + 确定性优先）
            cands
                .iter()
                .map(|c| {
                    let item_id = c.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
                    json!({
                        "clause_id": clause_id,
                        "item_id": item_id,
                        "matched": true,
                        "match_type": "exact",
                        "confidence": "high",
                        "similarity_score": 1.0,
                        "name_similarity": "本体概念精确匹配",
                        "keyword_overlap": [],
                        "reason": "concept_id 精确匹配（确定性信号，跳过 LLM）"
                    })
                })
                .collect()
        } else {
            // C5b 候选精排（可选通道）：仅当设置页配了 rerank 模型才生效；
            // 失败保留原序（宁降级不中断匹配），确定性 golden 路径默认不触发
            if settings.rerank_enabled() && cands.len() > 1 {
                let mut rerankable = cands.clone();
                match super::super::rerank::rerank_clause_candidates(
                    settings,
                    &clause,
                    &mut rerankable,
                ) {
                    Ok(()) => cands = rerankable,
                    Err(e) => eprintln!("[alignment] 重排序降级（保留原序）: {}", e),
                }
            }
            run_match(
                settings,
                standard,
                &clause,
                &cands,
                concept_ctx.as_ref(),
                chapter_ctx.as_ref(),
                &concept_matched_ids,
                cancel,
            )?
        };
        judgments.extend(js);
        completed.push(clause_id.to_string());
        if let Some(cb) = on_live.as_mut() {
            let provisional = assemble_matching(
                standard,
                report,
                &pairs,
                &skipped,
                &judgments,
                &[],
                &completed,
                Some(&item_source),
                true,
            );
            cb(provisional);
        }
    }
    // 3. planReview（纯函数）
    let review_queue = plan_review_queue(&judgments);

    // 4. review（逐判定 fan-out）
    let item_by_id: HashMap<&str, &Value> = report
        .get("test_items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("item_id").and_then(|v| v.as_str()).map(|id| (id, t)))
                .collect()
        })
        .unwrap_or_default();
    let clause_by_id: HashMap<&str, &Value> = standard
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

    let mut reviewed: Vec<Value> = Vec::new();
    for j in &review_queue {
        super::super::pipeline::check_cancel(cancel)?;
        let clause_id = j.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        let item_id = j.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
        let (Some(clause), Some(item)) = (clause_by_id.get(clause_id), item_by_id.get(item_id))
        else {
            continue;
        };
        let rj = run_review(settings, standard, clause, item, j, report, cancel)?;
        reviewed.push(rj);
        if let Some(cb) = on_live.as_mut() {
            let provisional = assemble_matching(
                standard,
                report,
                &pairs,
                &skipped,
                &judgments,
                &reviewed,
                &completed,
                Some(&item_source),
                true,
            );
            cb(provisional);
        }
    }

    // 5. finalize（live=false：全部条款计入未匹配）
    let result = assemble_matching(
        standard,
        report,
        &pairs,
        &skipped,
        &judgments,
        &reviewed,
        &completed,
        Some(&item_source),
        false,
    );
    Ok(result)
}
