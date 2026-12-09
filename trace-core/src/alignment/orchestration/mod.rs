// ============================================================================
// 对齐流水线图编排（P5-C4）
// ----------------------------------------------------------------------------
// 移植自前端 graphs/matchingGraph.js runMatching + graphs/verificationGraph.js
// runVerification 的图执行编排（节点体在 llm_nodes.rs / 纯函数模块）。
//
// 并发模型说明（与 JS LangGraph Send fan-out 的等价性）：
//   JS 用 Send 并行 fan-out（match/review/planLimits/execute）。Rust structured_call
//   经全局 LLM_LOCK 串行化（与导入流水线共享同一 LLM 通道），LLM 调用本身无法并行
//   提速；故此处按序循环 fan-out。结果与 JS 并行版完全一致——assemble_matching /
//   累积 checks 均按 key 去重、与完成顺序无关。确定性节点（prefilter/planReview/
//   matrix/finalize）为纯函数，无并发需求。
//   整体后台化（关窗不中断）由 run_alignment 的 spawn_blocking 承载。
// ============================================================================
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::assemble::{assemble_matching, assemble_verification};
use super::candidates::{prefilter, PrefilterInput};
use super::check_plan::{build_check_plan, profile_item};
use super::llm_nodes::{
    plan_review_queue, run_consistency, run_execute, run_match, run_review, run_summarize,
};
use super::matrix::build_matrix;
use super::ontology_index::ConceptIndex;
use super::pipeline::PipelineError;
use super::state::PipelineState;
use crate::import::llm::LlmSettings;
use crate::import::scope::derive_chapter_id;

/// ③ 匹配图编排：prefilter → match(逐条款) → planReview → review(逐判定) → finalize
///
/// 与 JS runMatching 一致：
///   - prefilter 纯代码预筛（向量命中/概念索引由调用方预计算传入）
///   - match 逐条款 fan-out（LLM 串行化，按序执行）；每条完成 → on_live(provisional)
///   - planReview 纯函数圈定复核范围（low 全量 + medium 非 exact）
///   - review 逐判定 fan-out；每条完成 → on_live(provisional)
///   - finalize 组装 { mappings, unmatched }（live=false，全部条款计入）
///
/// on_live：每条 match/review 完成 → 回调 provisional { mappings, unmatched }
pub mod matching;
pub mod verification;

pub use matching::*;
pub use verification::*;

#[allow(clippy::too_many_arguments)]
pub fn run_stage_matching(
    conn: &Connection,
    settings: &LlmSettings,
    state: &mut super::state::PipelineState,
    alignment_id: Option<&str>,
    ontology_snapshot: &Value,
    concept_vector_index: &HashMap<String, Vec<f64>>,
    domain_maps: &Value,
    cancel: &Arc<AtomicBool>,
) -> Result<(Vec<Value>, Value, Vec<Value>), PipelineError> {
    super::pipeline::check_cancel(cancel)?;

    // 从 state 取输入（clone 出局部，避免与下方 state 可变借用冲突）
    let standards: Vec<Value> = state
        .annotated_standards
        .as_ref()
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let report: Value = state.annotated_report.clone().unwrap_or(Value::Null);

    // resume：已完成标准集合（增量检查点）→ 循环内跳过
    let mut matched_ids: HashSet<String> = state
        .matched_standard_ids
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    // 累积器：从检查点恢复的既有映射 / 未匹配项（trustCp 时非空，否则调用方已清空）
    let mut mappings: Vec<Value> = state
        .mappings
        .as_ref()
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut unmatched = state.unmatched.as_ref().cloned().unwrap_or(json!({
        "standard_clauses_without_match": Vec::<Value>::new(),
        "report_items_without_match": Vec::<Value>::new(),
        "chapter_gates": Vec::<Value>::new()
    }));

    // 声明标准集合（最强信号，scope 门控不跳过）
    let (declared_matched, _declared_missing) =
        super::standard_match::check_declared_standards(&report, &standards);
    let declared_ids: HashSet<String> = declared_matched
        .iter()
        .filter_map(|m| {
            m.get("standard_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .collect();
    let rep_domain_id = report.get("domain_id").and_then(|v| v.as_str());

    // 报告级本体条目（标准级本体门控 / 章节概念门控共用）
    let report_id = report
        .get("report_id")
        .or_else(|| report.get("report_no"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let report_ontology_entries: Vec<Value> =
        crate::db::ontology::get_report_ontology_conn(conn, report_id).unwrap_or_default();

    let concepts = ontology_snapshot
        .get("concepts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let ch_index = super::ontology_index::build_concept_index(&concepts, &[]);

    for std in &standards {
        super::pipeline::check_cancel(cancel)?;
        let std_id = std
            .get("standard_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let std_no = std
            .get("standard_no")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        // resume：已完成标准跳过（其映射已在 state.mappings 中）
        if matched_ids.contains(std_id) {
            continue;
        }
        let is_declared = declared_ids.contains(std_id);

        // ---- 领域门控 ----
        let mut gate: Option<Value> = None;
        let std_domain_ids: Vec<String> = std
            .get("domain_ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(rep_d) = rep_domain_id {
            if !std_domain_ids.is_empty() && !std_domain_ids.iter().any(|d| d == rep_d) {
                let by_id = domain_maps.get("byId");
                let std_names = std_domain_ids
                    .iter()
                    .filter_map(|id| by_id.and_then(|m| m.get(id)).and_then(|v| v.as_str()))
                    .collect::<Vec<_>>()
                    .join("/");
                let rep_name = by_id
                    .and_then(|m| m.get(rep_d))
                    .and_then(|v| v.as_str())
                    .unwrap_or(rep_d);
                gate = Some(json!({
                    "verdict": "not_applicable",
                    "reasons": [format!("领域不匹配：标准属「{}」，报告属「{}」", std_names, rep_name)],
                    "confidence": "high", "gated": true, "dimension": "domain"
                }));
            }
        }

        // ---- 本体门控（优先）----
        let mut ont_gate_result: Option<Value> = None; // P4c：捕获本体门控结果（diff 观测用，原始判定、LLM 复核前）
        if gate.is_none() {
            let std_entries =
                crate::db::ontology::get_standard_ontology_conn(conn, std_id).unwrap_or_default();
            let ont_gate = super::ontology_match::check_ontology_applicability(
                ontology_snapshot,
                &std_entries,
                &report_ontology_entries,
            );
            ont_gate_result = Some(ont_gate.clone()); // P4c：捕获结果
            if ont_gate
                .get("gated")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                if ont_gate.get("verdict").and_then(|v| v.as_str()) == Some("not_applicable") {
                    // 二阶段评审：规则判不适用 → LLM 复核（仅明确判适用才翻案）
                    let mut reviewed = ont_gate.clone();
                    if let Ok(Some(r)) = super::llm_nodes::review_ontology_applicability(
                        settings,
                        std,
                        ontology_snapshot,
                        &std_entries,
                        &report_ontology_entries,
                        &ont_gate,
                        cancel,
                    ) {
                        if r.get("applies").and_then(|v| v.as_bool()).unwrap_or(false) {
                            let reason = r.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                            reviewed = json!({
                                "verdict": "applies",
                                "reasons": [format!("本体门控判不适用，LLM 复核翻案：「{}」，继续条款匹配", reason)],
                                "confidence": "medium", "gated": true, "dimension": null, "llmOverridden": true
                            });
                        }
                    }
                    gate = Some(reviewed);
                } else {
                    gate = Some(ont_gate);
                }
            }
        }

        // ---- legacy scope 门控（兜底）----
        let mut legacy_gate_result: Option<Value> = None;
        if gate.is_none() {
            let lg = super::gating::check_standard_applicability(std, &report);
            legacy_gate_result = Some(lg.clone());
            gate = Some(lg);
        } else if ont_gate_result.is_some() {
            // P4c 双跑对照：本体已门控时 legacy 原本被短路跳过，这里独立补跑一次，
            // 否则两侧永远相等、diff 恒为 0，观测数据无意义。（纯函数，无 LLM 成本）
            legacy_gate_result = Some(super::gating::check_standard_applicability(std, &report));
        }
        let gate = gate.unwrap();

        // P4c: scope diff 观测——本体门控 vs 硬编码门控**全量**比较记录（退役观测，含一致行提供分母）
        if let (Some(ont), Some(legacy)) = (&ont_gate_result, &legacy_gate_result) {
            let ont_verdict = ont
                .get("verdict")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let legacy_verdict = legacy
                .get("verdict")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            if ont_verdict != legacy_verdict {
                eprintln!(
                    "[scope-diff] {}: ontology={} legacy={}",
                    std_no, ont_verdict, legacy_verdict
                );
            }
            let detail = |g: &Value| {
                let gated = g.get("gated").and_then(|v| v.as_bool()).unwrap_or(false);
                let reasons = g
                    .get("reasons")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|r| r.as_str())
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                    .unwrap_or_default();
                format!("[gated={}] {}", gated, reasons)
            };
            let ont_detail = detail(ont);
            let legacy_detail = detail(legacy);
            let _ = crate::db::scope_diff::insert(
                conn,
                alignment_id,
                std_id,
                Some(std_no),
                ont_verdict,
                legacy_verdict,
                Some(&ont_detail),
                Some(&legacy_detail),
            );
        }

        // not_applicable 且非声明标准 → 跳过（可测条款记未匹配）
        if gate.get("verdict").and_then(|v| v.as_str()) == Some("not_applicable") && !is_declared {
            let reasons = gate
                .get("reasons")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|r| r.as_str())
                        .collect::<Vec<_>>()
                        .join("；")
                })
                .unwrap_or_default();
            for c in std
                .get("clauses")
                .and_then(|v| v.as_array())
                .unwrap_or(&Vec::new())
                .iter()
                .filter(|c| {
                    c.get("is_testable_item")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                })
            {
                unmatched["standard_clauses_without_match"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({
                        "standard_id": std_id,
                        "clause_id": c.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
                        "reason": format!("标准不适用：{}", reasons)
                    }));
            }
            // 门控跳过也提交检查点（与 JS commitStd 一致：匹配或门控跳过均算完成）
            matched_ids.insert(std_id.to_string());
            state.matched_standard_ids = Some(json!(matched_ids));
            state.mappings = Some(json!(mappings));
            state.unmatched = Some(unmatched.clone());
            if let Some(aid) = alignment_id {
                let _ = super::checkpoint::save_pipeline_state(conn, aid, state);
            }
            continue;
        }

        // ---- 章节级收窄（设备词 + declared 硬门控 + LLM 复核）----
        let mut excluded_chapters: HashSet<String> = HashSet::new();
        let mut chapter_exclude_reason: HashMap<String, String> = HashMap::new();
        if !is_declared {
            excluded_chapters =
                super::gating::get_excluded_chapter_ids(std, &report, Some(&ch_index));
            if let Some(chapters) = std.get("chapters").and_then(|v| v.as_array()) {
                if !chapters.is_empty() {
                    let mut decl_excluded = super::gating::get_declared_chapter_exclusions(
                        std,
                        &report,
                        ontology_snapshot,
                        Some(concept_vector_index),
                    );
                    if !decl_excluded.is_empty() {
                        if let Ok(Some(verdicts)) = super::llm_nodes::review_chapter_exclusions(
                            settings,
                            std,
                            &report,
                            &decl_excluded,
                            ontology_snapshot,
                            cancel,
                        ) {
                            let mut kept = Vec::new();
                            for ex in &decl_excluded {
                                let ch_id =
                                    ex.get("chapterId").and_then(|v| v.as_str()).unwrap_or("");
                                let v = verdicts.get(ch_id);
                                if v.is_some_and(|v| {
                                    v.get("applies").and_then(|x| x.as_bool()).unwrap_or(false)
                                }) {
                                    let r = v
                                        .unwrap()
                                        .get("reason")
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("");
                                    unmatched["chapter_gates"].as_array_mut().unwrap().push(json!({
                                        "standard_id": std_id, "chapter_id": ch_id, "verdict": "applies",
                                        "reason": format!("LLM 复核翻案：{}", r)
                                    }));
                                } else {
                                    kept.push(ex.clone());
                                    let llm_reason = v
                                        .map(|v| {
                                            v.get("reason").and_then(|x| x.as_str()).unwrap_or("")
                                        })
                                        .unwrap_or("");
                                    let base =
                                        ex.get("reason").and_then(|x| x.as_str()).unwrap_or("");
                                    let full = if llm_reason.is_empty() {
                                        base.to_string()
                                    } else {
                                        format!("{}（LLM 复核：{}）", base, llm_reason)
                                    };
                                    unmatched["chapter_gates"].as_array_mut().unwrap().push(json!({
                                        "standard_id": std_id, "chapter_id": ch_id, "verdict": "excluded",
                                        "reason": full
                                    }));
                                }
                            }
                            decl_excluded = kept;
                        }
                        for ex in &decl_excluded {
                            let ch_id = ex
                                .get("chapterId")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            excluded_chapters.insert(ch_id.clone());
                            chapter_exclude_reason.insert(
                                ch_id,
                                format!(
                                    "章节范围不适用(declared)：{}",
                                    ex.get("reason").and_then(|x| x.as_str()).unwrap_or("")
                                ),
                            );
                        }
                    }
                }
            }
        }

        // 过滤被排除章节的可测条款（记未匹配）
        let match_std = if excluded_chapters.is_empty() {
            std.clone()
        } else {
            let is_excluded = |c: &Value| {
                c.get("is_testable_item")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    && c.get("clause_id")
                        .and_then(|v| v.as_str())
                        .and_then(derive_chapter_id)
                        .map(|ch| excluded_chapters.contains(&ch))
                        .unwrap_or(false)
            };
            for c in std
                .get("clauses")
                .and_then(|v| v.as_array())
                .unwrap_or(&Vec::new())
                .iter()
                .filter(|c| is_excluded(c))
            {
                let ch = c
                    .get("clause_id")
                    .and_then(|v| v.as_str())
                    .and_then(derive_chapter_id)
                    .unwrap_or_default();
                unmatched["standard_clauses_without_match"].as_array_mut().unwrap().push(json!({
                    "standard_id": std_id,
                    "clause_id": c.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
                    "reason": chapter_exclude_reason.get(&ch).cloned().unwrap_or_else(|| {
                        format!("章节不适用：设备不匹配报告（{}）", c.get("chapter_title").and_then(|v| v.as_str()).unwrap_or(c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("")))
                    })
                }));
            }
            let mut ms = std.clone();
            if let Some(clauses) = ms.get_mut("clauses").and_then(|v| v.as_array_mut()) {
                let filtered: Vec<Value> = clauses
                    .iter()
                    .filter(|c| !is_excluded(c))
                    .cloned()
                    .collect();
                *clauses = filtered;
            }
            ms
        };

        // ---- 章节级检查点（v18）：按章节顺序匹配，每完成一章即保存进度 ----
        // 恢复时跳过已完成章节（state.matched_chapters[stdId]）
        let std_matched_chs: HashSet<String> = state
            .matched_chapters
            .as_ref()
            .and_then(|v| v.get(std_id))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c.as_str())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();

        // 按章节分组可测条款（derive_chapter_id 从 clause_id 反推章号）
        let mut ch_map: HashMap<String, Vec<Value>> = HashMap::new();
        for c in match_std
            .get("clauses")
            .and_then(|v| v.as_array())
            .unwrap_or(&Vec::new())
        {
            if !c
                .get("is_testable_item")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let ch_id = c
                .get("clause_id")
                .and_then(|v| v.as_str())
                .and_then(derive_chapter_id)
                .unwrap_or_else(|| "_unknown".to_string());
            ch_map.entry(ch_id).or_default().push(c.clone());
        }
        let mut ch_groups: Vec<(String, Vec<Value>)> = ch_map.into_iter().collect();
        ch_groups.sort_by_key(|a| chapter_sort_key(&a.0));

        // 无可测条款或仅单章 → 回退单次调用（兼容无 is_testable_item 的旧数据 / 小标准）
        let use_chapter_loop = ch_groups.len() > 1;

        if use_chapter_loop {
            let ch_order: Vec<String> = ch_groups.iter().map(|(ch, _)| ch.clone()).collect();
            let total_chs = ch_order.len();
            let pending_chs: Vec<String> = ch_order
                .iter()
                .filter(|ch| !std_matched_chs.contains(*ch))
                .cloned()
                .collect();
            let done_chs = total_chs - pending_chs.len();
            if done_chs > 0 {
                eprintln!(
                    "[alignment] {} 章节级恢复：{}/{} 章已完成，续跑 {} 章",
                    std_no,
                    done_chs,
                    total_chs,
                    pending_chs.len()
                );
            }
            let mut matched_chs: HashSet<String> = std_matched_chs.clone();
            // 非可测条款（prefilter 需要完整条款列表做适用性判定）
            let non_testable: Vec<Value> = match_std
                .get("clauses")
                .and_then(|v| v.as_array())
                .unwrap_or(&Vec::new())
                .iter()
                .filter(|c| {
                    !c.get("is_testable_item")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                })
                .cloned()
                .collect();

            for ch_id in &pending_chs {
                super::pipeline::check_cancel(cancel)?; // 章节边界：取消在此生效
                let ch_clauses: Vec<Value> = ch_groups
                    .iter()
                    .find(|(ch, _)| ch == ch_id)
                    .map(|(_, clauses)| clauses.clone())
                    .unwrap_or_default();
                // 构建「章节标准」：仅含本章可测条款 + 全部非可测条款
                let mut ch_std = match_std.clone();
                let mut ch_clauses_all = non_testable.clone();
                ch_clauses_all.extend(ch_clauses);
                if let Some(clauses) = ch_std.get_mut("clauses").and_then(|v| v.as_array_mut()) {
                    *clauses = ch_clauses_all;
                }
                // 向量候选（C5 增强）：本章可测条款批量生成查询向量 → report_item 库检索
                let clause_vector_hits = build_clause_vector_hits(conn, settings, &ch_std);
                let empty_neg: HashMap<String, HashSet<String>> = HashMap::new();
                let result = run_matching(
                    settings,
                    &ch_std,
                    &report,
                    &clause_vector_hits,
                    Some(&ch_index),
                    Some(concept_vector_index),
                    &empty_neg,
                    cancel,
                    None,
                )?;
                process_match_result(&result, std_id, &mut mappings, &mut unmatched);
                // 章节级检查点：本章完成即持久化
                matched_chs.insert(ch_id.clone());
                let mut all_matched_chs = state.matched_chapters.clone().unwrap_or(json!({}));
                let chs_vec: Vec<String> = matched_chs.iter().cloned().collect();
                all_matched_chs[std_id] = json!(chs_vec);
                state.matched_chapters = Some(all_matched_chs);
                state.mappings = Some(json!(mappings));
                state.unmatched = Some(unmatched.clone());
                if let Some(aid) = alignment_id {
                    let _ = super::checkpoint::save_pipeline_state(conn, aid, state);
                }
            }
        } else {
            // 单章 / 无可测条款：整体一次匹配（兼容旧行为）
            // 向量候选（C5 增强）：embedding 不可用时静默降级为空（仅规则/概念候选）
            let clause_vector_hits = build_clause_vector_hits(conn, settings, &match_std);
            let empty_neg: HashMap<String, HashSet<String>> = HashMap::new();
            let result = run_matching(
                settings,
                &match_std,
                &report,
                &clause_vector_hits,
                Some(&ch_index),
                Some(concept_vector_index),
                &empty_neg,
                cancel,
                None,
            )?;
            process_match_result(&result, std_id, &mut mappings, &mut unmatched);
        }

        // ---- N4 引用链：已匹配条款沿引用边展开 → 被引用条款视为「引用覆盖」----
        let all_matched: Vec<String> = mappings
            .iter()
            .filter(|m| {
                m.get("standard_ref")
                    .and_then(|v| v.get("standard_id"))
                    .and_then(|v| v.as_str())
                    == Some(std_id)
            })
            .filter_map(|m| {
                m.get("standard_ref")
                    .and_then(|v| v.get("clause_id"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .collect();
        let clause_refs: Vec<Value> = std
            .get("clauseRefs")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let all_clause_ids: Vec<String> = std
            .get("clauses")
            .and_then(|v| v.as_array())
            .unwrap_or(&Vec::new())
            .iter()
            .filter_map(|c| {
                c.get("clause_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .collect();
        let covered = super::reference_chain::expand_covered_clauses(
            &all_matched,
            &clause_refs,
            Some(&all_clause_ids),
        );
        if !covered.is_empty() {
            let std_unmatched: Vec<Value> = unmatched["standard_clauses_without_match"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|u| u.get("standard_id").and_then(|v| v.as_str()) == Some(std_id))
                .collect();
            let marked =
                super::reference_chain::mark_covered_by_reference(&std_unmatched, &covered);
            let all = unmatched["standard_clauses_without_match"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut new_all: Vec<Value> = all
                .into_iter()
                .filter(|u| u.get("standard_id").and_then(|v| v.as_str()) != Some(std_id))
                .collect();
            new_all.extend(marked);
            unmatched["standard_clauses_without_match"] = json!(new_all);
        }

        // ---- 增量检查点：本标准完成（匹配或门控跳过）后持久化进度 → 中断后从下一标准续跑 ----
        matched_ids.insert(std_id.to_string());
        state.matched_standard_ids = Some(json!(matched_ids));
        state.mappings = Some(json!(mappings));
        state.unmatched = Some(unmatched.clone());
        if let Some(aid) = alignment_id {
            let _ = super::checkpoint::save_pipeline_state(conn, aid, state);
        }
    }

    // v21: 匹配完成 → 实例化检验方案（独立实体，落 DB）
    let plans = if !mappings.is_empty() {
        super::verification_plan::instantiate_plans(
            conn,
            alignment_id.unwrap_or(""),
            &mappings,
            &standards,
            &report,
        )
    } else {
        Vec::new()
    };
    // 检验方案持久化到 state（验证阶段直用 + 断点边界；与 JS state.verificationPlans 一致）
    state
        .extra
        .insert("verificationPlans".to_string(), json!(plans));

    Ok((mappings, unmatched, plans))
}

/// ④ 检测项目执行阶段编排（移植 JS runStageVerification）
///
/// resume：state.verification && state.output 已存在 → 跳过（已完成）。
/// 否则调 run_verification（planChecks → planLimits → execute → consistency → matrix → summarize），
/// 结果写回 state（verification / check_plans / output）并保存检查点。
/// on_live：逐条实时披露（partialMatrix + checks），由调用方（run_alignment）接 ThrottledEmitter。
#[allow(clippy::type_complexity)]
pub fn run_stage_verification(
    conn: &Connection,
    settings: &LlmSettings,
    state: &mut PipelineState,
    alignment_id: Option<&str>,
    cancel: &Arc<AtomicBool>,
    on_live: Option<&mut dyn FnMut((Vec<Value>, Vec<Value>))>,
) -> Result<(), PipelineError> {
    super::pipeline::check_cancel(cancel)?;
    // resume：验证 + 输出均已存在 → 跳过
    if state.verification.is_some() && state.output.is_some() {
        return Ok(());
    }
    let standards: Vec<Value> = state
        .annotated_standards
        .as_ref()
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let report: Value = state.annotated_report.clone().unwrap_or(Value::Null);
    let mappings: Vec<Value> = state
        .mappings
        .as_ref()
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let unmatched = state.unmatched.clone().unwrap_or(json!({
        "standard_clauses_without_match": Vec::<Value>::new(),
        "report_items_without_match": Vec::<Value>::new(),
        "chapter_gates": Vec::<Value>::new()
    }));
    let verification_plans = state.extra.get("verificationPlans").cloned();

    let result = run_verification(
        conn,
        settings,
        &standards,
        &report,
        &mappings,
        &unmatched,
        verification_plans.as_ref(),
        cancel,
        on_live,
    )?;
    state.verification = Some(result.get("verification").cloned().unwrap_or(Value::Null));
    state.check_plans = Some(result.get("check_plans").cloned().unwrap_or(json!([])));
    state.output = Some(result.get("output").cloned().unwrap_or(Value::Null));
    if let Some(aid) = alignment_id {
        let _ = super::checkpoint::save_pipeline_state(conn, aid, state);
    }
    Ok(())
}

/// 组装会话结果（移植 JS buildSessionResult；与 registerSession 数据结构一致）
///
/// B2 质量门控：映射率 < 10% 且总条款数 > 0 → status=degraded + quality_warning。
/// alignment_id 用调用方传入的会话 id（Tauri 模型下 id 由前端预生成，非 JS 的运行时随机）。
pub fn build_session_result(state: &PipelineState, alignment_id: &str) -> Value {
    let mappings: Vec<Value> = state
        .mappings
        .as_ref()
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    // unmatched 保证三键对象形状（前端 AlignmentWorkspace 直接读 .report_items_without_match，
    // 缺键/空对象会导致 .length 崩溃白屏 —— 与前端 registerPartialSession 同口径）
    let mut unmatched = state.unmatched.clone().unwrap_or_else(|| json!({}));
    if !unmatched.is_object() {
        unmatched = json!({});
    }
    {
        let obj = unmatched.as_object_mut().unwrap();
        obj.entry("standard_clauses_without_match".to_string())
            .or_insert_with(|| json!([]));
        obj.entry("report_items_without_match".to_string())
            .or_insert_with(|| json!([]));
        obj.entry("chapter_gates".to_string())
            .or_insert_with(|| json!([]));
    }
    let unmatched_count = unmatched
        .get("standard_clauses_without_match")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let total_clauses = unmatched_count + mappings.len();
    let mapping_rate = if total_clauses > 0 {
        mappings.len() as f64 / total_clauses as f64
    } else {
        0.0
    };
    let is_degraded = mapping_rate < 0.10 && total_clauses > 0;

    let report: Value = state.annotated_report.clone().unwrap_or(Value::Null);
    let standards: Vec<Value> = state
        .annotated_standards
        .as_ref()
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let standard_ids: Vec<Value> = standards
        .iter()
        .filter_map(|s| s.get("standard_id").cloned())
        .collect();
    let created_at = chrono::Utc::now().to_rfc3339();

    // output 保证对象形状（前端 buildSession 直接读 .traffic_light_matrix，
    // matching_only 阶段 output 尚未产出 → 给空结构而非 null，避免注册会话时崩溃）
    let output = state
        .output
        .clone()
        .filter(|v| v.is_object())
        .unwrap_or_else(|| {
            json!({ "traffic_light_matrix": Vec::<Value>::new(), "evidence_chains": Vec::<Value>::new(), "summary": Value::Null })
        });
    // P1-3：向量召回降级路径（pipeline 阶段记入 state.extra），透传给前端提示
    let degraded_paths = state
        .extra
        .get("degraded_paths")
        .cloned()
        .unwrap_or(json!([]));
    let mut session = json!({
        "alignment_session": {
            "alignment_id": alignment_id,
            "created_at": created_at,
            "engine_version": "langgraph-v0.1",
            "report_id": report.get("report_no").cloned().unwrap_or(Value::Null),
            "standard_ids": standard_ids,
            "status": if is_degraded { "degraded" } else { "completed" },
            "operator": "TraceLink LLM 流水线",
            "degraded_paths": degraded_paths
        },
        "mapping_layer": { "mappings": mappings, "unmatched": unmatched },
        "verification": state.verification.clone().unwrap_or(Value::Null),
        "check_plans": state.check_plans.clone().unwrap_or(json!([])),
        "output": output
    });
    if is_degraded {
        session["alignment_session"]["quality_warning"] = json!(format!(
            "映射率异常低（{}%），可能原因：标准/报告本体未标引、章节结构缺失。建议重新导入标准或报告后再次对齐。",
            (mapping_rate * 100.0) as i64
        ));
    }
    json!({
        "standards": standards,
        "report": report,
        "session": session
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> LlmSettings {
        LlmSettings {
            base_url: "http://127.0.0.1:9".into(), // 不可达：LLM 韧性测试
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

    fn empty_hits() -> HashMap<String, Vec<String>> {
        HashMap::new()
    }

    fn empty_neg() -> HashMap<String, HashSet<String>> {
        HashMap::new()
    }

    /// 向量候选：无可测条款 → 空 map（不触发 embedding 调用）
    #[test]
    fn build_clause_vector_hits_no_testable_clauses() {
        let conn = Connection::open_in_memory().unwrap();
        let standard = json!({
            "standard_id": "s1",
            "clauses": [
                {"clause_id": "6.1", "title": "互感器试验", "is_testable_item": false, "keywords": []}
            ]
        });
        let hits = build_clause_vector_hits(&conn, &settings(), &standard);
        assert!(hits.is_empty());
    }

    /// 向量候选：embedding 服务不可达 → 静默降级为空 map（不 panic、不阻断主流程）
    #[test]
    fn build_clause_vector_hits_embedding_unavailable_degrades() {
        let conn = Connection::open_in_memory().unwrap();
        let standard = json!({
            "standard_id": "s1",
            "clauses": [
                {"clause_id": "6.1", "title": "互感器试验", "is_testable_item": true, "keywords": ["互感器", "试验"]}
            ]
        });
        // settings().base_url 指向不可达端口 → embed_batch 失败 → 降级为空
        let hits = build_clause_vector_hits(&conn, &settings(), &standard);
        assert!(hits.is_empty());
    }

    /// 确定性路径：全部可测条款不适用 → prefilter 0 对 → 无 LLM 调用 → finalize 全未匹配
    #[test]
    fn run_matching_all_inapplicable_no_llm() {
        let standard = json!({
            "standard_id": "s1",
            "clauses": [
                {"clause_id": "6.1", "title": "互感器试验", "is_testable_item": true, "applies_to": {"适用对象": "互感器"}, "keywords": []}
            ]
        });
        let report = json!({
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "变压器油试验", "test_method": ""}]
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let res = run_matching(
            &settings(),
            &standard,
            &report,
            &empty_hits(),
            None,
            None,
            &empty_neg(),
            &cancel,
            None,
        )
        .expect("无 LLM 调用应成功");
        assert_eq!(res["mappings"].as_array().unwrap().len(), 0);
        let um = &res["unmatched"];
        // 6.1 不适用 → 未匹配（标准侧）
        assert_eq!(um["standard_clauses_without_match"][0]["clause_id"], "6.1");
        // i1 未匹配到任何条款（报告侧）
        assert_eq!(um["report_items_without_match"][0]["item_id"], "i1");
    }

    /// LLM 不可达：有适用条款 → match 节点 structured_call 失败 → run_matching 传播错误
    #[test]
    fn run_matching_llm_unreachable_propagates() {
        let standard = json!({
            "standard_id": "s1",
            "clauses": [
                {"clause_id": "5.1", "title": "变压器油试验", "is_testable_item": true, "applies_to": {"适用对象": "变压器"}, "keywords": ["变压器油"]}
            ]
        });
        let report = json!({
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "变压器油试验", "test_method": ""}]
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let res = run_matching(
            &settings(),
            &standard,
            &report,
            &empty_hits(),
            None,
            None,
            &empty_neg(),
            &cancel,
            None,
        );
        assert!(res.is_err(), "LLM 不可达应返回 Err（与 JS 图失败一致）");
        assert!(!res.unwrap_err().is_cancelled(), "是 LLM 错误而非取消");
    }

    /// 取消：已取消 → 立即返回 Cancelled（不进 prefilter 后循环）
    #[test]
    fn run_matching_cancelled() {
        let standard = json!({"standard_id": "s1", "clauses": []});
        let report = json!({"subject": {}, "test_items": []});
        let cancel = Arc::new(AtomicBool::new(true));
        let res = run_matching(
            &settings(),
            &standard,
            &report,
            &empty_hits(),
            None,
            None,
            &empty_neg(),
            &cancel,
            None,
        );
        assert!(res.unwrap_err().is_cancelled());
    }
    /// ④ planChecks 预检：无实测值 + 数值限值 → pending（on_live 捕获）；consistencyCheck LLM 不可达 → Err
    #[test]
    fn run_verification_precheck_pending_and_llm_failure() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let standard = json!({
            "standard_id": "s1",
            "standard_no": "GB/T 1094",
            "clauses": [
                {"clause_id": "5.1", "title": "绝缘电阻", "is_testable_item": true, "requirement_type": "mandatory", "test_requirement": {"limits": [{"type": "threshold", "accept_criteria": "≥1000MΩ"}]}}
            ]
        });
        let report = json!({
            "report_no": "R1",
            "test_items": [{"item_id": "i1", "name": "绝缘电阻", "measured_values": []}]
        });
        let mappings = vec![json!({
            "standard_ref": {"standard_id": "s1", "clause_id": "5.1"},
            "report_ref": {"item_id": "i1"}
        })];
        let unmatched =
            json!({"standard_clauses_without_match": [], "report_items_without_match": []});
        let cancel = Arc::new(AtomicBool::new(false));
        let mut live_calls = 0;
        let mut last_checks: Vec<Value> = Vec::new();
        let res = run_verification(
            &conn,
            &settings(),
            std::slice::from_ref(&standard),
            &report,
            &mappings,
            &unmatched,
            None,
            &cancel,
            Some(&mut |(_matrix, checks)| {
                live_calls += 1;
                last_checks = checks;
            }),
        );
        // planChecks 预检触发 on_live，且含 pending 限值比对
        assert!(live_calls >= 1, "planChecks 预检应触发 on_live");
        assert!(
            last_checks
                .iter()
                .any(|c| c["result"] == "pending" && c["check_type"] == "限值比对"),
            "应含 pending 预检（无实测值 + 数值限值）"
        );
        // consistencyCheck LLM 不可达 → Err（非取消）
        assert!(res.is_err(), "consistencyCheck LLM 不可达应返回 Err");
        assert!(!res.unwrap_err().is_cancelled());
    }

    /// ④ 取消：已取消 → 立即返回 Cancelled（不进 planChecks 后 LLM）
    #[test]
    fn run_verification_cancelled() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let standard = json!({"standard_id": "s1", "clauses": []});
        let report = json!({"test_items": []});
        let cancel = Arc::new(AtomicBool::new(true));
        let res = run_verification(
            &conn,
            &settings(),
            &[standard],
            &report,
            &[],
            &json!({}),
            None,
            &cancel,
            None,
        );
        assert!(res.unwrap_err().is_cancelled());
    }
    /// run_stage_matching 用 DB：本体标引 + 检验方案 + 模板表
    fn stage_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE standard_ontology (standard_id TEXT, concept_id TEXT, property_id TEXT, property_value TEXT);
             CREATE TABLE report_ontology (report_id TEXT, concept_id TEXT, property_id TEXT, property_value TEXT);
             CREATE TABLE verification_plans (
                plan_id TEXT PRIMARY KEY, session_id TEXT, standard_id TEXT, clause_id TEXT,
                item_id TEXT, mapping_key TEXT, plan_type TEXT, checks TEXT, status TEXT,
                result TEXT, evidence TEXT, plan_source TEXT, created_at TEXT, updated_at TEXT
            );
             CREATE TABLE clause_check_templates (
                standard_id TEXT, clause_id TEXT, check_index INTEGER, check_type TEXT,
                limit_text TEXT, spec_template TEXT, executor_hint TEXT, source TEXT, jdm TEXT
            );
             CREATE TABLE scope_diff_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, standard_id TEXT NOT NULL,
                standard_no TEXT, ontology_verdict TEXT NOT NULL, hardcoded_verdict TEXT NOT NULL,
                ontology_detail TEXT, hardcoded_detail TEXT, is_diff INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );",
        )
        .unwrap();
        conn
    }

    /// 领域门控：标准领域 ≠ 报告领域 → 跳过（0 映射，可测条款记未匹配）
    #[test]
    fn run_stage_matching_domain_gate_skips() {
        let conn = stage_db();
        let standards = vec![json!({
            "standard_id": "s1", "standard_no": "GB/T 1094", "domain_ids": ["d1"],
            "clauses": [{"clause_id": "5.1", "is_testable_item": true, "applies_to": {"适用对象": "变压器"}, "keywords": []}]
        })];
        let report = json!({
            "report_id": "r1", "domain_id": "d2",
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "n", "test_method": ""}]
        });
        let domain_maps = json!({"byId": {"d1": "变电", "d2": "配电"}});
        let snapshot = json!({"concepts": [], "properties": []});
        let cvi: HashMap<String, Vec<f64>> = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = PipelineState::new_alignment(json!(standards), report.clone());
        let (mappings, unmatched, plans) = run_stage_matching(
            &conn,
            &settings(),
            &mut state,
            Some("sess"),
            &snapshot,
            &cvi,
            &domain_maps,
            &cancel,
        )
        .unwrap();
        assert!(mappings.is_empty());
        assert!(plans.is_empty());
        assert!(unmatched["standard_clauses_without_match"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["standard_id"] == "s1"
                && u["reason"].as_str().unwrap().contains("领域不匹配")));
    }

    /// 本体门控：标准/报告概念不相关 → not_applicable → LLM 复核（不可达维持）→ 跳过
    #[test]
    fn run_stage_matching_ontology_gate_skips() {
        let conn = stage_db();
        conn.execute("INSERT INTO standard_ontology (standard_id, concept_id, property_id, property_value) VALUES ('s1','c1','','')", []).unwrap();
        conn.execute("INSERT INTO report_ontology (report_id, concept_id, property_id, property_value) VALUES ('r1','c2','','')", []).unwrap();
        let standards = vec![json!({
            "standard_id": "s1", "standard_no": "GB/T 1094",
            "clauses": [{"clause_id": "5.1", "is_testable_item": true, "applies_to": {"适用对象": "变压器"}, "keywords": []}]
        })];
        let report = json!({
            "report_id": "r1",
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "n", "test_method": ""}]
        });
        let domain_maps = json!({"byId": {}});
        let snapshot = json!({
            "concepts": [
                {"id": "c1", "name": "变压器", "parentId": ""},
                {"id": "c2", "name": "断路器", "parentId": ""}
            ],
            "properties": []
        });
        let cvi: HashMap<String, Vec<f64>> = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = PipelineState::new_alignment(json!(standards), report.clone());
        let (mappings, unmatched, plans) = run_stage_matching(
            &conn,
            &settings(),
            &mut state,
            Some("sess"),
            &snapshot,
            &cvi,
            &domain_maps,
            &cancel,
        )
        .unwrap();
        assert!(mappings.is_empty());
        assert!(plans.is_empty());
        assert!(unmatched["standard_clauses_without_match"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["standard_id"] == "s1"
                && u["reason"].as_str().unwrap().contains("标准不适用")));
    }

    /// 取消：预取消 → Err(Cancelled)
    #[test]
    fn run_stage_matching_cancel() {
        let conn = stage_db();
        let standards = vec![json!({"standard_id": "s1", "clauses": []})];
        let report = json!({"report_id": "r1", "test_items": []});
        let domain_maps = json!({"byId": {}});
        let snapshot = json!({"concepts": [], "properties": []});
        let cvi: HashMap<String, Vec<f64>> = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(true));
        let mut state = PipelineState::new_alignment(json!(standards), report.clone());
        let res = run_stage_matching(
            &conn,
            &settings(),
            &mut state,
            Some("sess"),
            &snapshot,
            &cvi,
            &domain_maps,
            &cancel,
        );
        assert!(res.unwrap_err().is_cancelled());
    }

    /// P4c scope diff 观测：本体门控 gated（c1≠c2 → not_applicable）→ 独立补跑 legacy → 全量比较记录（scope_diff_log）
    #[test]
    fn run_stage_matching_scope_diff_observation() {
        let conn = stage_db();
        conn.execute("INSERT INTO standard_ontology (standard_id, concept_id, property_id, property_value) VALUES ('s1','c1','','')", []).unwrap();
        conn.execute("INSERT INTO report_ontology (report_id, concept_id, property_id, property_value) VALUES ('r1','c2','','')", []).unwrap();
        let standards = vec![json!({
            "standard_id": "s1", "standard_no": "GB/T 1094",
            "clauses": [{"clause_id": "5.1", "is_testable_item": true, "applies_to": {"适用对象": "变压器"}, "keywords": []}]
        })];
        let report = json!({
            "report_id": "r1",
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "n", "test_method": ""}]
        });
        let domain_maps = json!({"byId": {}});
        let snapshot = json!({
            "concepts": [
                {"id": "c1", "name": "变压器", "parentId": ""},
                {"id": "c2", "name": "断路器", "parentId": ""}
            ],
            "properties": []
        });
        let cvi: HashMap<String, Vec<f64>> = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = PipelineState::new_alignment(json!(standards), report.clone());
        let _ = run_stage_matching(
            &conn,
            &settings(),
            &mut state,
            Some("sess"),
            &snapshot,
            &cvi,
            &domain_maps,
            &cancel,
        )
        .unwrap();
        // 本体门控 gated（c1≠c2）→ 独立补跑 legacy → 全量比较记录 1 行
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM scope_diff_log WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "应记录一条 scope diff 比较");
        let ont_v: String = conn
            .query_row(
                "SELECT ontology_verdict FROM scope_diff_log WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            ont_v, "not_applicable",
            "本体门控判 not_applicable（c1≠c2）"
        );
        let session_id: Option<String> = conn
            .query_row(
                "SELECT session_id FROM scope_diff_log WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            session_id.as_deref(),
            Some("sess"),
            "session_id 应为 alignment_id"
        );
    }

    /// 章节级检查点：标准含 2 章（5、6）→ 章节循环 → matched_chapters 记录两章
    #[test]
    fn run_stage_matching_chapter_checkpoint() {
        let conn = stage_db();
        let standards = vec![json!({
            "standard_id": "s1", "standard_no": "GB/T 1094",
            "clauses": [
                {"clause_id": "5.1", "is_testable_item": true, "applies_to": {"适用对象": "互感器"}, "keywords": []},
                {"clause_id": "6.1", "is_testable_item": true, "applies_to": {"适用对象": "互感器"}, "keywords": []}
            ]
        })];
        let report = json!({
            "report_id": "r1",
            "subject": {"适用对象": "变压器"}, // 不匹配 → 条款不适用（无 LLM 调用）
            "test_items": [{"item_id": "i1", "name": "n", "test_method": ""}]
        });
        let domain_maps = json!({"byId": {}});
        let snapshot = json!({"concepts": [], "properties": []});
        let cvi: HashMap<String, Vec<f64>> = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = PipelineState::new_alignment(json!(standards), report.clone());
        let _ = run_stage_matching(
            &conn,
            &settings(),
            &mut state,
            Some("sess"),
            &snapshot,
            &cvi,
            &domain_maps,
            &cancel,
        )
        .unwrap();
        // 2 章（5、6）→ 章节循环 → matched_chapters 记录两章
        let chs = state
            .matched_chapters
            .as_ref()
            .and_then(|v| v.get("s1"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let ch_set: HashSet<String> = chs
            .iter()
            .filter_map(|c| c.as_str())
            .map(|s| s.to_string())
            .collect();
        assert!(ch_set.contains("5"), "应含第 5 章");
        assert!(ch_set.contains("6"), "应含第 6 章");
    }

    /// 章节级 resume：matched_chapters 含第 5 章 → 续跑跳过第 5 章（不重跑），仅处理第 6 章
    #[test]
    fn run_stage_matching_chapter_resume_skips() {
        let conn = stage_db();
        let standards = vec![json!({
            "standard_id": "s1", "standard_no": "GB/T 1094",
            "clauses": [
                {"clause_id": "5.1", "is_testable_item": true, "applies_to": {"适用对象": "互感器"}, "keywords": []},
                {"clause_id": "6.1", "is_testable_item": true, "applies_to": {"适用对象": "互感器"}, "keywords": []}
            ]
        })];
        let report = json!({
            "report_id": "r1",
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "n", "test_method": ""}]
        });
        let domain_maps = json!({"byId": {}});
        let snapshot = json!({"concepts": [], "properties": []});
        let cvi: HashMap<String, Vec<f64>> = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = PipelineState::new_alignment(json!(standards), report.clone());
        // 模拟首跑：第 5 章已完成（matched_chapters 记录 + unmatched 含 5.1）
        state.matched_chapters = Some(json!({"s1": ["5"]}));
        state.unmatched = Some(json!({
            "standard_clauses_without_match": [
                {"standard_id": "s1", "clause_id": "5.1", "reason": "不适用"}
            ],
            "report_items_without_match": []
        }));
        let _ = run_stage_matching(
            &conn,
            &settings(),
            &mut state,
            Some("sess"),
            &snapshot,
            &cvi,
            &domain_maps,
            &cancel,
        )
        .unwrap();
        // 续跑：跳过第 5 章（不重跑），仅处理第 6 章 → unmatched 恰 2 条（5.1 预置 + 6.1 新增，5.1 未重复追加）
        let unmatched = state.unmatched.as_ref().unwrap();
        let scwm = unmatched["standard_clauses_without_match"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(
            scwm.len(),
            2,
            "应恰 2 条未匹配（5.1 预置 + 6.1 新增；若第 5 章被重跑则 3 条）"
        );
        let clause_ids: HashSet<String> = scwm
            .iter()
            .filter_map(|u| {
                u.get("clause_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .collect();
        assert!(
            clause_ids.contains("5.1") && clause_ids.contains("6.1"),
            "应含 5.1（预置）+ 6.1（第 6 章处理）"
        );
        // matched_chapters 含两章
        let chs = state
            .matched_chapters
            .as_ref()
            .and_then(|v| v.get("s1"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let ch_set: HashSet<String> = chs
            .iter()
            .filter_map(|c| c.as_str())
            .map(|s| s.to_string())
            .collect();
        assert!(
            ch_set.contains("5") && ch_set.contains("6"),
            "matched_chapters 应含两章"
        );
    }

    /// resume：matched_standard_ids 含 s1 → 跳过 s1（不重跑匹配），保留既有映射
    #[test]
    fn run_stage_matching_resume_skips_matched() {
        let conn = stage_db();
        let standards = vec![json!({
            "standard_id": "s1", "standard_no": "GB/T 1094",
            "clauses": [{"clause_id": "5.1", "is_testable_item": true, "applies_to": {"适用对象": "变压器"}, "keywords": []}]
        })];
        let report = json!({
            "report_id": "r1",
            "subject": {"适用对象": "变压器"},
            "test_items": [{"item_id": "i1", "name": "n", "test_method": ""}]
        });
        // 检查点：s1 已完成，既有 1 条映射
        let mut state = PipelineState::new_alignment(json!(standards), report.clone());
        state.matched_standard_ids = Some(json!(["s1"]));
        state.mappings = Some(
            json!([{"standard_ref": {"standard_id": "s1", "clause_id": "5.1"}, "report_ref": {"item_id": "i1"}}]),
        );
        state.unmatched = Some(
            json!({"standard_clauses_without_match": [], "report_items_without_match": [], "chapter_gates": []}),
        );
        let domain_maps = json!({"byId": {}});
        let snapshot = json!({"concepts": [], "properties": []});
        let cvi: HashMap<String, Vec<f64>> = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let (mappings, _unmatched, _plans) = run_stage_matching(
            &conn,
            &settings(),
            &mut state,
            Some("sess"),
            &snapshot,
            &cvi,
            &domain_maps,
            &cancel,
        )
        .unwrap();
        // s1 被跳过：映射保持检查点中的 1 条（未重跑、未重复）
        assert_eq!(mappings.len(), 1);
        assert_eq!(mappings[0]["standard_ref"]["clause_id"], "5.1");
    }
    /// build_session_result：映射率 < 10% → degraded + quality_warning
    #[test]
    fn build_session_result_degraded() {
        let mut state = PipelineState::new_alignment(
            json!([{"standard_id": "s1", "standard_no": "GB/T 1094"}]),
            json!({"report_no": "R-001", "report_id": "r1"}),
        );
        // 1 映射 + 20 未匹配 → 映射率 ~4.8% < 10%
        state.mappings = Some(
            json!([{"standard_ref": {"standard_id": "s1", "clause_id": "5.1"}, "report_ref": {"item_id": "i1"}}]),
        );
        let mut um = Vec::new();
        for i in 0..20 {
            um.push(json!({"standard_id": "s1", "clause_id": format!("c{}", i), "reason": "x"}));
        }
        state.unmatched = Some(
            json!({"standard_clauses_without_match": um, "report_items_without_match": [], "chapter_gates": []}),
        );
        let res = build_session_result(&state, "ALN-TEST");
        assert_eq!(
            res["session"]["alignment_session"]["alignment_id"],
            "ALN-TEST"
        );
        assert_eq!(res["session"]["alignment_session"]["status"], "degraded");
        assert!(res["session"]["alignment_session"]["quality_warning"]
            .as_str()
            .unwrap()
            .contains("映射率异常低"));
        assert_eq!(res["session"]["alignment_session"]["report_id"], "R-001");
        assert_eq!(
            res["session"]["mapping_layer"]["mappings"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    /// build_session_result：映射率健康 → completed（无 quality_warning）
    #[test]
    fn build_session_result_completed() {
        let mut state = PipelineState::new_alignment(
            json!([{"standard_id": "s1"}]),
            json!({"report_no": "R-002"}),
        );
        state.mappings = Some(
            json!([{"standard_ref": {"standard_id": "s1", "clause_id": "5.1"}, "report_ref": {"item_id": "i1"}}]),
        );
        state.unmatched = Some(
            json!({"standard_clauses_without_match": [], "report_items_without_match": [], "chapter_gates": []}),
        );
        let res = build_session_result(&state, "ALN-TEST2");
        assert_eq!(res["session"]["alignment_session"]["status"], "completed");
        assert!(res["session"]["alignment_session"]
            .get("quality_warning")
            .is_none());
    }

    /// build_session_result：degraded_paths 透传（P1-3 向量召回降级提示）
    #[test]
    fn build_session_result_degraded_paths_passthrough() {
        let mut state = PipelineState::new_alignment(
            json!([{"standard_id": "s1"}]),
            json!({"report_no": "R-003"}),
        );
        state.mappings = Some(
            json!([{"standard_ref": {"standard_id": "s1", "clause_id": "5.1"}, "report_ref": {"item_id": "i1"}}]),
        );
        state.unmatched = Some(
            json!({"standard_clauses_without_match": [], "report_items_without_match": [], "chapter_gates": []}),
        );
        // 无 degraded_paths → 空数组（前端不提示）
        let res = build_session_result(&state, "ALN-DP1");
        assert_eq!(
            res["session"]["alignment_session"]["degraded_paths"],
            json!([])
        );
        // 记入 vector 降级（pipeline 阶段 concept 向量为空时写入）→ 透传给前端
        state
            .extra
            .insert("degraded_paths".to_string(), json!(["vector"]));
        let res = build_session_result(&state, "ALN-DP2");
        assert_eq!(
            res["session"]["alignment_session"]["degraded_paths"],
            json!(["vector"])
        );
    }

    /// run_stage_verification resume：verification && output 已存在 → 跳过（无 LLM 调用）
    #[test]
    fn run_stage_verification_resume_skips() {
        let conn = stage_db();
        let mut state = PipelineState::new_alignment(
            json!([{"standard_id": "s1", "clauses": []}]),
            json!({"report_id": "r1", "test_items": []}),
        );
        state.verification = Some(json!({"report_to_standard": {"checks": []}}));
        state.output = Some(json!({"traffic_light_matrix": [], "summary": {}}));
        let cancel = Arc::new(AtomicBool::new(false));
        // 不应触发 LLM（LLM 不可达），resume 直接返回 Ok
        let res =
            run_stage_verification(&conn, &settings(), &mut state, Some("sess"), &cancel, None);
        assert!(res.is_ok());
    }

    /// run_stage_verification 取消：预取消 → Err(Cancelled)
    #[test]
    fn run_stage_verification_cancel() {
        let conn = stage_db();
        let mut state = PipelineState::new_alignment(
            json!([{"standard_id": "s1", "clauses": []}]),
            json!({"report_id": "r1", "test_items": []}),
        );
        let cancel = Arc::new(AtomicBool::new(true));
        let res =
            run_stage_verification(&conn, &settings(), &mut state, Some("sess"), &cancel, None);
        assert!(res.unwrap_err().is_cancelled());
    }
}
