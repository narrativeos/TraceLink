// ============================================================================
// 真实数据 rerank A/B（手动运行，不进门禁）
// ----------------------------------------------------------------------------
// 目的：量化「重排序通道」对真实对齐匹配阶段的影响（before→after）。
//
// 运行方式（读真实库只读 + 真实 LLM 端点，故 --ignored，且不进 check.sh）：
//   cd src-tauri
//   TRACE_LLM_API_KEY=sk-… cargo test --test real-data-rerank-ab -- --ignored --nocapture
//
// 设计：
//   1. 真实库只读打开（不写任何表；run_stage 的检查点写入路径不经过）；
//   2. 装配与生产同源：db get_report/get_standard → PipelineState →
//      load_matching_context（层级数据补全）→ build_clause_vector_hits → prefilter；
//   3. Arm A（rerank off）：prefilter 原序；Arm B：逐对 rerank_clause_candidates；
//      两臂共享同一份 clause_vector_hits（embedding 通道状态对两臂一致）；
//   4. LLM 预算封顶：只在「top1 或次序变化」的条款（≤12）+ 次序不变对照组（≤4）
//      上跑 run_match，两臂各一次；其余条款只比候选序（免费）。
//   5. 指标：top1 变更率 / 次序变更率；LLM 选中项在两臂候选表中的名次；
//      判定翻转清单（matched item 变化 = rerank 真正改变了结论的条款）。
//
// 已知偏差（如实披露）：向量路依赖 Ollama 在跑；未跑通时两臂同为空，A/B 仍然成立。
// ============================================================================
#![cfg(test)]
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use trace_core::alignment::candidates::{prefilter, PrefilterInput};
use trace_core::alignment::llm_nodes::run_match;
use trace_core::alignment::ontology_index::build_concept_index;
use trace_core::alignment::pipeline::load_matching_context;
use trace_core::alignment::rerank::rerank_clause_candidates;
use trace_core::alignment::state::PipelineState;
use trace_core::db;
use trace_core::import::llm::{self, LlmSettings};
use trace_core::import::scope::derive_chapter_id;

const STD_ID: &str = "STD-GB501502016";
const MAX_CHANGED: usize = 12;
const MAX_CONTROL: usize = 4;

fn db_path() -> Option<std::path::PathBuf> {
    let p = std::env::var_os("HOME").map(|h| {
        std::path::PathBuf::from(h)
            .join("Library/Application Support/com.narrativeos.tracelink/tracelink.db")
    })?;
    p.exists().then_some(p)
}

fn item_ids(cands: &[Value]) -> Vec<String> {
    cands
        .iter()
        .filter_map(|c| c.get("item_id").and_then(|v| v.as_str()).map(String::from))
        .collect()
}

fn matched_ids(judgments: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = judgments
        .iter()
        .filter(|j| j.get("matched").and_then(|v| v.as_bool()).unwrap_or(false))
        .filter_map(|j| j.get("item_id").and_then(|v| v.as_str()).map(String::from))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn rank_of(list: &[String], id: &str) -> Option<usize> {
    list.iter().position(|x| x == id)
}

/// 局域网端点偶发瞬时断连（os error 65）：重试 2 次；仍失败则本对保留原序并计数。
fn rerank_with_retry(
    settings: &LlmSettings,
    clause: &Value,
    cands: &mut Vec<Value>,
    failures: &mut usize,
) {
    for attempt in 0..3 {
        match rerank_clause_candidates(settings, clause, cands) {
            Ok(()) => return,
            Err(e) => {
                if attempt == 2 {
                    *failures += 1;
                    eprintln!("  rerank 重试耗尽（本对保留原序）：{e}");
                } else {
                    std::thread::sleep(Duration::from_millis(1500));
                }
            }
        }
    }
}

#[test]
#[ignore = "真实库 + 真实 LLM 端点，手动运行：TRACE_LLM_API_KEY=sk-… cargo test --test real-data-rerank-ab -- --ignored --nocapture"]
fn real_data_rerank_ab() {
    let Some(path) = db_path() else {
        eprintln!(
            "SKIP：真实库不存在（~/Library/Application Support/com.narrativeos.tracelink/tracelink.db）"
        );
        return;
    };
    let key = match std::env::var("TRACE_LLM_API_KEY") {
        Ok(k) if k.starts_with("sk-") => k,
        _ => {
            eprintln!("SKIP：需要 TRACE_LLM_API_KEY（LiteLLM 虚拟 key，sk- 前缀）");
            return;
        }
    };

    // 只读打开真实库（WAL 可读；任何写都会报错，天然防污染）
    let conn = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("真实库只读打开失败");

    // ---- 输入装配（与生产同源）----
    let mut report = db::reports::get_report_impl(&conn, "RPT-洛口主变试验报告6")
        .ok()
        .flatten()
        .expect("报告加载失败");
    let standard =
        db::standards::get_standard_impl(&conn, STD_ID).ok().flatten().expect("标准加载失败");
    report.as_object_mut().unwrap().entry("alignment_id").or_insert(json!("rerank-ab"));
    let mut state = PipelineState::new_alignment(json!([standard]), json!(report));
    let ctx = load_matching_context(&conn, &mut state);
    let concepts: Vec<Value> = ctx
        .ontology_snapshot
        .get("concepts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let ch_index = build_concept_index(&concepts, &[]);
    let standard = state
        .annotated_standards
        .as_ref()
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .cloned()
        .expect("load_matching_context 未补全标准");
    let report = state.annotated_report.clone().expect("load_matching_context 未补全报告");

    // ---- 设置：生产 blob + 注入 key；A 臂关 rerank，B 臂开 ----
    let mut settings = llm::load_settings(&conn).expect("load_settings 失败");
    settings.api_key = key;
    // 端点上的模型名可能随部署改名（400 Invalid model name），允许 env 覆盖 chat 模型。
    if let Ok(m) = std::env::var("TRACE_CHAT_MODEL") {
        settings.model = m;
    }
    let mut settings_after = settings.clone();
    settings.rerank_model = String::new();
    settings_after.rerank_model =
        std::env::var("TRACE_RERANK_MODEL").unwrap_or_else(|_| "qwen3-rerank".into());
    // 沙箱网络限制下的开发通道：TRACE_PROXY_BASE 把 chat + rerank 都改指本地转发器
    //（scripts/dev/litellm_proxy.py）；不设则直连 blob 里的端点。
    if let Ok(pb) = std::env::var("TRACE_PROXY_BASE") {
        settings.base_url = pb.clone();
        settings_after.base_url = pb.clone();
        settings_after.rerank_base_url = pb;
    }
    settings_after.rerank_model =
        std::env::var("TRACE_RERANK_MODEL").unwrap_or_else(|_| "qwen3-rerank".into());

    eprintln!(
        "chat 端点 {} 模型 {} ｜ embedding 端点 {} 模型 {} ｜ B 臂 rerank 模型 {}",
        settings.base_url,
        settings.model,
        settings.embedding_base_url,
        settings.embedding_model,
        settings_after.rerank_model
    );

    // ---- 共享输入：向量命中一次算好，两臂同源 ----
    let clause_vector_hits =
        trace_core::alignment::orchestration::verification::build_clause_vector_hits(
            &conn, &settings, &standard,
        );
    eprintln!("向量命中条款数：{}", clause_vector_hits.len());

    let neg_map = std::collections::HashMap::<String, HashSet<String>>::new();
    let pre = prefilter(&PrefilterInput {
        standard: &standard,
        report: &report,
        clause_vector_hits: &clause_vector_hits,
        concept_index: Some(&ch_index),
        concept_vector_index: Some(&ctx.concept_vector_index),
        negative_item_ids: &neg_map,
    });
    eprintln!(
        "prefilter：{} 对（适用条款），跳过 {} 条；其中候选≥2 的对参与 A/B",
        pre.pairs.len(),
        pre.skipped.len()
    );

    // ---- Arm A / Arm B：B 逐对精排（免费，不调 LLM）----
    let cancel = Arc::new(AtomicBool::new(false));
    let mut changed: Vec<(String, Vec<String>, Vec<String>)> = Vec::new(); // clause, A序, B序
    let mut control: Vec<(String, Vec<String>)> = Vec::new();
    let mut multi = 0usize;
    let mut top1_changed = 0usize;
    let mut order_changed = 0usize;
    let mut rerank_failures = 0usize;
    for p in &pre.pairs {
        let clause = p.get("clause").cloned().unwrap_or(Value::Null);
        let clause_id = clause.get("clause_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut cands: Vec<Value> =
            p.get("candidates").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if cands.len() < 2 {
            continue;
        }
        multi += 1;
        let before = item_ids(&cands);
        rerank_with_retry(&settings_after, &clause, &mut cands, &mut rerank_failures);
        let after = item_ids(&cands);
        if before != after {
            order_changed += 1;
            if before.first() != after.first() {
                top1_changed += 1;
            }
            if changed.len() < MAX_CHANGED {
                changed.push((clause_id, before, after));
            }
        } else if control.len() < MAX_CONTROL {
            control.push((clause_id, before));
        }
    }
    eprintln!(
        "候选≥2 的条款 {multi}：次序变化 {order_changed}（top1 变化 {top1_changed}）；rerank 失败 {rerank_failures}；LLM 复核样本：变更 {} + 对照 {}",
        changed.len(),
        control.len()
    );

    // ---- 两臂 run_match（LLM 复核，封顶 16 条款 × 2 臂）----
    let mut rows: Vec<Value> = Vec::new();
    let chapters: Vec<Value> =
        standard.get("chapters").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut sample: Vec<(String, bool)> =
        changed.iter().map(|(c, _, _)| (c.clone(), true)).collect::<Vec<_>>();
    sample.extend(control.iter().map(|(c, _)| (c.clone(), false)));
    let pair_by_id: std::collections::HashMap<String, &Value> = pre
        .pairs
        .iter()
        .map(|p| {
            (
                p.get("clause")
                    .and_then(|c| c.get("clause_id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                p,
            )
        })
        .collect();

    for (clause_id, was_changed) in sample {
        let Some(p) = pair_by_id.get(&clause_id) else { continue };
        let clause = p.get("clause").cloned().unwrap_or(Value::Null);
        let concept_ctx = p.get("conceptCtx").cloned();
        let concept_matched_ids: Vec<String> = p
            .get("conceptMatchedIds")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let chapter_ctx: Option<Value> = derive_chapter_id(&clause_id).and_then(|ch_id| {
            chapters
                .iter()
                .find(|c| c.get("chapterId").and_then(|v| v.as_str()) == Some(&ch_id))
                .map(|ch| {
                    json!({
                        "title": ch.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                        "scope": ch.get("scope").cloned().unwrap_or(Value::Null)
                    })
                })
        });

        let base_cands: Vec<Value> =
            p.get("candidates").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let mut after_cands = base_cands.clone();
        rerank_with_retry(&settings_after, &clause, &mut after_cands, &mut rerank_failures);
        // 截断通道：TRACE_TRUNC_N=n 时，B 臂只送 rerank 后 top-n 候选给 LLM。
        let trunc_n: Option<usize> =
            std::env::var("TRACE_TRUNC_N").ok().and_then(|s| s.parse().ok());
        let order_b_full = item_ids(&after_cands);
        if let Some(n) = trunc_n {
            after_cands.truncate(n);
        }

        let ja = run_match(
            &settings,
            &standard,
            &clause,
            &base_cands,
            concept_ctx.as_ref(),
            chapter_ctx.as_ref(),
            &concept_matched_ids,
            &cancel,
        );
        let jb = run_match(
            &settings_after,
            &standard,
            &clause,
            &after_cands,
            concept_ctx.as_ref(),
            chapter_ctx.as_ref(),
            &concept_matched_ids,
            &cancel,
        );
        let (ma, mb) = (
            ja.as_ref().map(|j| matched_ids(j)).unwrap_or_default(),
            jb.as_ref().map(|j| matched_ids(j)).unwrap_or_default(),
        );
        // 任一臂 LLM 失败 → 本条不参与翻转/名次统计（只留错误记录）
        let ok = ja.is_ok() && jb.is_ok();
        rows.push(json!({
            "clause_id": clause_id,
            "changed": was_changed,
            "order_a": item_ids(&base_cands),
            "order_b": order_b_full,
            "match_a": ma,
            "match_b": mb,
            "flip": ma != mb,
            "ok": ok,
            "err_a": ja.err().map(|e| e.to_string()),
            "err_b": jb.err().map(|e| e.to_string()),
        }));
        eprintln!(
            "  [{}] {}  A={:?} B={:?}{}",
            if was_changed { "变更" } else { "对照" },
            clause_id,
            ma,
            mb,
            if ma != mb && ok {
                "  ← 判定翻转"
            } else if !ok {
                "  ← LLM 调用失败，不计入"
            } else {
                ""
            }
        );
    }

    // ---- 汇总 ----
    let flips: Vec<&Value> = rows
        .iter()
        .filter(|r| r["flip"].as_bool().unwrap() && r["ok"].as_bool().unwrap())
        .collect();
    let mut rank_sum_a = 0usize;
    let mut rank_sum_b = 0usize;
    let mut rank_n = 0usize;
    for r in &rows {
        if !r["ok"].as_bool().unwrap() {
            continue;
        }
        let order_a: Vec<String> = r["order_a"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let order_b: Vec<String> = r["order_b"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        for id in r["match_a"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()) {
            if let (Some(a), Some(b)) = (rank_of(&order_a, id), rank_of(&order_b, id)) {
                rank_sum_a += a;
                rank_sum_b += b;
                rank_n += 1;
            }
        }
    }
    eprintln!("\n==== A/B 汇总 ====");
    // 项级：以 A 臂命中项为参照，统计 B 臂保留/额外命中（截断实验的关键指标）
    let mut hit_a = 0usize;
    let mut tot_a = 0usize;
    let mut extra_b = 0usize;
    for r in &rows {
        if !r["ok"].as_bool().unwrap() {
            continue;
        }
        let ma: Vec<&str> =
            r["match_a"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        let mb: Vec<&str> =
            r["match_b"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        tot_a += ma.len();
        hit_a += ma.iter().filter(|id| mb.contains(id)).count();
        extra_b += mb.iter().filter(|id| !ma.contains(id)).count();
    }
    if tot_a > 0 {
        eprintln!(
            "项级（相对 A 臂）：A 命中 {tot_a} 项，B 保留 {hit_a}（召回 {:.0}%），B 额外命中 {extra_b}",
            100.0 * hit_a as f64 / tot_a as f64
        );
    }
    eprintln!("候选≥2 条款：{multi}；次序变化 {order_changed}；top1 变化 {top1_changed}；rerank 失败 {rerank_failures}");
    eprintln!(
        "LLM 复核 {} 条（失败 {}）：判定翻转 {}",
        rows.len(),
        rows.iter().filter(|r| !r["ok"].as_bool().unwrap()).count(),
        flips.len()
    );
    if rank_n > 0 {
        eprintln!(
            "LLM 最终选中项的平均候选名次：A {:.2} → B {:.2}（n={rank_n}，越小=LLM 选得越靠前）",
            rank_sum_a as f64 / rank_n as f64,
            rank_sum_b as f64 / rank_n as f64
        );
    }
    let out = std::env::var("TRACE_AB_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("rerank-ab-result.json"));
    std::fs::write(&out, serde_json::to_string_pretty(&json!(rows)).unwrap()).unwrap();
    eprintln!("逐条明细：{}", out.display());
}
