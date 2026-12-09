// ============================================================================
// rerank 排序质量评测（测量件，不是门禁）
// ----------------------------------------------------------------------------
// 两档模式（真实 HTTP 调用进不了确定性门禁 —— golden 契约要求 rerank_model
// 空 = 通道关闭；本文件只做人工触发的效果测量）：
//
// A. golden 模式：tests/golden 用例的 expected.mappings 作真值，度量期望项
//    位次 before→after。注意：golden 是召回专用 fixture（每条款候选常为 1），
//    位次样本可能过少 —— 这是 fixture 形态使然，不代表 rerank 无效。
// B. live 模式（RERANK_EVAL_STANDARD_ID + RERANK_EVAL_REPORT_ID）：直接读
//    本机 SQLite（TRACELINK_DB，默认 ~/.TraceLink/tracelink.db）的真实标准 ×
//    报告跑生产 prefilter，对候选 ≥2 的条款比较 before→after 顺序。
//    无复核真值时输出的是重排幅度与 top-1 稳定性，供人工眼检。
//    输入 shape 镜像 golden fixture（clauseOnto/itemOnto camelCase 内嵌），
//    与流水线注入可能有细节差 —— smoke 口径，不作契约。
//
// 运行：
//   cargo test --test rerank_eval -- --ignored --nocapture
//   RERANK_EVAL_API_KEY=*** [RERANK_EVAL_STANDARD_ID=STD-x RERANK_EVAL_REPORT_ID=RPT-x
//     RERANK_EVAL_LIMIT=10] cargo test --test rerank_eval -- --ignored --nocapture
// 端点默认 http://192.168.1.130:4000/v1 + qwen3-rerank（RERANK_EVAL_BASE_URL /
// RERANK_EVAL_MODEL 覆盖）。
// ============================================================================
use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use serde_json::{json, Value};
use trace_core::alignment::candidates::{prefilter, PrefilterInput};
use trace_core::alignment::ontology_index::build_concept_index;
use trace_core::alignment::rerank::rerank_clause_candidates;
use trace_core::import::llm::LlmSettings;

fn settings() -> LlmSettings {
    let api_key = std::env::var("RERANK_EVAL_API_KEY")
        .expect("请通过 RERANK_EVAL_API_KEY 传入 rerank 端点 key");
    LlmSettings {
        base_url: std::env::var("RERANK_EVAL_BASE_URL")
            .unwrap_or_else(|_| "http://192.168.1.130:4000/v1".into()),
        api_key,
        model: "_unused".into(),
        temperature: 0.0,
        enable_thinking: false,
        embedding_base_url: String::new(),
        embedding_api_key: String::new(),
        embedding_model: String::new(),
        rerank_base_url: String::new(),
        rerank_api_key: String::new(),
        rerank_model: std::env::var("RERANK_EVAL_MODEL").unwrap_or_else(|_| "qwen3-rerank".into()),
        vector_top_k: 10,
        vector_min_score: 0.5,
    }
}

fn cases() -> Vec<(String, Value)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../web-ui/tests/golden");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("tests/golden 目录缺失")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let raw = std::fs::read_to_string(&p).expect("golden 用例读取失败");
            let v: Value = serde_json::from_str(&raw).unwrap();
            (v["id"].as_str().unwrap_or("?").to_string(), v)
        })
        .collect()
}

fn arr(v: &Value, key: &str) -> Vec<Value> {
    v.get(key).and_then(|a| a.as_array()).cloned().unwrap_or_default()
}

/// 通用行读取：列名 → 值（NULL 跳过；文本按原样）
fn rows_of(conn: &Connection, sql: &str, args: &[rusqlite::types::Value]) -> Vec<Value> {
    let mut stmt = match conn.prepare(sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(), // live 模式对可选表宽容
    };
    let n = stmt.column_count();
    let names: Vec<String> =
        (0..n).map(|i| stmt.column_name(i).unwrap_or("").to_string()).collect();
    stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
        let mut m = serde_json::Map::new();
        for (i, name) in names.iter().enumerate() {
            let v: rusqlite::types::Value = r.get(i)?;
            let j = match v {
                rusqlite::types::Value::Null => continue,
                rusqlite::types::Value::Integer(i) => json!(i),
                rusqlite::types::Value::Real(f) => json!(f),
                rusqlite::types::Value::Text(s) => json!(s),
                rusqlite::types::Value::Blob(_) => Value::Null,
            };
            m.insert(name.clone(), j);
        }
        Ok(Value::Object(m))
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

/// 文本参数（便于 rows_of 拼参）
fn p(s: &str) -> Vec<rusqlite::types::Value> {
    vec![rusqlite::types::Value::Text(s.to_string())]
}

/// 文本列里的 JSON 数组字符串 → 数组（非 JSON 时按空白切分；空 → []）
fn parse_json_array(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::String(s)) => serde_json::from_str::<Vec<Value>>(s)
            .unwrap_or_else(|_| s.split_whitespace().map(|w| json!(w)).collect()),
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// 本机 DB → {standard, report, concepts, relations}（shape 镜像 golden fixture）
fn load_live(std_id: &str, rpt_id: &str) -> (Value, Value, Vec<Value>, Vec<Value>) {
    let db_path = std::env::var("TRACELINK_DB")
        .or_else(|_| std::env::var("HOME").map(|h| format!("{h}/.TraceLink/tracelink.db")))
        .expect("TRACELINK_DB / HOME 均不可用");
    let conn = Connection::open(&db_path).unwrap_or_else(|e| panic!("打开 {db_path} 失败: {e}"));

    let std_row = rows_of(&conn, "SELECT * FROM standards WHERE standard_id=?1", &p(std_id));
    let rpt_row = rows_of(&conn, "SELECT * FROM reports WHERE report_id=?1", &p(rpt_id));
    assert!(!std_row.is_empty() && !rpt_row.is_empty(), "标准或报告不存在: {std_id} / {rpt_id}");

    let mut clauses: Vec<Value> = rows_of(
        &conn,
        "SELECT clause_id,title,chapter_id,chapter_title,content,requirement_type,is_testable_item,keywords,applies_to FROM clauses WHERE standard_id=?1 ORDER BY clause_id",
        &p(std_id),
    )
    .into_iter()
    .map(|mut c| {
        let t = c.get("is_testable_item").cloned().unwrap_or(Value::Null);
        let testable = t
            .as_i64()
            .map(|i| i != 0)
            .unwrap_or_else(|| t.as_str().map(|s| s == "1").unwrap_or(false));
        let kw = parse_json_array(c.get("keywords"));
        let ap = parse_json_array(c.get("applies_to"));
        if let Some(o) = c.as_object_mut() {
            o.insert("is_testable_item".into(), json!(testable));
            o.insert("keywords".into(), Value::Array(kw));
            o.insert("applies_to".into(), Value::Array(ap));
        }
        c
    })
    .collect();
    clauses.sort_by_key(|c| c["clause_id"].as_str().unwrap_or("").to_string());

    let chapters =
        rows_of(&conn, "SELECT * FROM standard_chapters WHERE standard_id=?1", &p(std_id));
    let clause_onto: Vec<Value> = rows_of(
        &conn,
        "SELECT co.clause_id, co.concept_id, oc.name FROM clause_ontology co LEFT JOIN ontology_concepts oc ON oc.id=co.concept_id WHERE co.standard_id=?1",
        &p(std_id),
    )
    .into_iter()
    .map(|r| {
        json!({"clauseId": r["clause_id"], "conceptId": r["concept_id"], "conceptName": r.get("name").cloned().unwrap_or(Value::Null)})
    })
    .collect();

    let mut report = rpt_row[0].clone();
    if let Some(s) = report.get("subject").and_then(|v| v.as_str()).map(str::to_string) {
        report["subject"] = serde_json::from_str(&s).unwrap_or(json!({}));
    } else if report.get("subject").is_none() {
        report["subject"] = json!({});
    }
    report["test_items"] = Value::Array(rows_of(
        &conn,
        "SELECT item_id,name,test_method FROM report_items WHERE report_id=?1 ORDER BY item_id",
        &p(rpt_id),
    ));
    report["itemOnto"] = Value::Array(
        rows_of(
            &conn,
            "SELECT io.item_id, io.concept_id, oc.name FROM item_ontology io JOIN report_items ri ON ri.item_id=io.item_id LEFT JOIN ontology_concepts oc ON oc.id=io.concept_id WHERE ri.report_id=?1",
            &p(rpt_id),
        )
        .into_iter()
        .map(|r| {
            json!({"itemId": r["item_id"], "conceptId": r["concept_id"], "conceptName": r.get("name").cloned().unwrap_or(Value::Null)})
        })
        .collect(),
    );

    let concepts: Vec<Value> =
        rows_of(&conn, "SELECT id,name,aliases,parent_id AS parentId FROM ontology_concepts", &[]);
    let mut relations = rows_of(&conn, "SELECT * FROM concept_relations", &[]);
    relations.extend(rows_of(
        &conn,
        "SELECT from_concept_id, to_concept_id, relation FROM review_concept_links WHERE scope IN ('global', ?1)",
        &p(std_id),
    ));

    let standard = json!({
        "standard_id": std_row[0]["standard_id"],
        "standard_no": std_row[0].get("standard_no").cloned().unwrap_or(Value::Null),
        "standard_name": std_row[0].get("standard_name").cloned().unwrap_or(Value::Null),
        "clauses": clauses,
        "chapters": chapters,
        "clauseOnto": clause_onto,
    });
    (standard, report, concepts, relations)
}

/// 对 prefilter 输出逐条款做 before→after 位次对照的公共度量
struct Shift {
    n: usize,
    top1_changed: usize,
    abs_shift_sum: usize,
}

impl Shift {
    fn new() -> Self {
        Shift { n: 0, top1_changed: 0, abs_shift_sum: 0 }
    }
}

/// 对单条款候选集比较 rerank 前后顺序（打印前 5）
fn measure_clause(
    label: &str,
    s: &LlmSettings,
    clause: &Value,
    mut cands: Vec<Value>,
    out: &mut Shift,
) -> Result<(), String> {
    let names = |cs: &Vec<Value>| -> Vec<String> {
        cs.iter()
            .map(|c| {
                format!(
                    "{} {}",
                    c["item_id"].as_str().unwrap_or("?"),
                    c["name"].as_str().unwrap_or("")
                )
            })
            .collect()
    };
    let before = names(&cands);
    rerank_clause_candidates(s, clause, &mut cands)?;
    let after = names(&cands);
    let rb: Vec<usize> =
        before.iter().map(|x| after.iter().position(|y| y == x).unwrap_or(0)).collect();
    let mut changed = 0usize;
    for (i, r) in rb.iter().enumerate() {
        changed += r.abs_diff(i);
    }
    out.n += 1;
    out.abs_shift_sum += changed / 2; // 交换一次算 1 个位移对
    if before.first() != after.first() {
        out.top1_changed += 1;
    }
    println!(
        "{label}: 候选 {}\n  before: {}\n  after : {}",
        before.len(),
        before[..before.len().min(5)].join(" | "),
        after[..after.len().min(5)].join(" | ")
    );
    Ok(())
}

// ==== A. golden 模式 ========================================================

fn rank_of(ids: &[String], want: &str) -> Option<usize> {
    ids.iter().position(|x| x == want).map(|p| p + 1)
}

#[test]
#[ignore = "需真实 rerank 端点：-- --ignored --nocapture（测量件，非门禁）"]
fn rerank_ranking_eval_golden() {
    let s = settings();
    let mut n = 0usize;
    let (mut top1_b, mut top1_a) = (0usize, 0usize);
    for (case_id, case) in cases() {
        let mappings = case["expected"]["mappings"].as_object().cloned().unwrap_or_default();
        if mappings.is_empty() {
            continue;
        }
        let snapshot = case.get("snapshot").cloned().unwrap_or(Value::Null);
        let index = build_concept_index(&arr(&snapshot, "concepts"), &arr(&snapshot, "relations"));
        let result = prefilter(&PrefilterInput {
            standard: &case["standard"],
            report: &case["report"],
            clause_vector_hits: &HashMap::new(),
            concept_index: Some(&index),
            concept_vector_index: None,
            negative_item_ids: &HashMap::<String, HashSet<String>>::new(),
        });
        for pair in &result.pairs {
            let clause_id = match pair["clause"]["clause_id"].as_str() {
                Some(x) => x.to_string(),
                None => continue,
            };
            let want = match mappings.get(&clause_id).and_then(|v| v.as_str()) {
                Some(w) if !w.is_empty() => w.to_string(),
                _ => continue,
            };
            let mut cands = arr(pair, "candidates");
            if cands.len() < 2 {
                continue;
            }
            let before: Vec<String> =
                cands.iter().map(|c| c["item_id"].as_str().unwrap_or("").to_string()).collect();
            rerank_clause_candidates(&s, &pair["clause"], &mut cands)
                .unwrap_or_else(|e| panic!("rerank 调用失败（{case_id} {clause_id}）: {e}"));
            let after: Vec<String> =
                cands.iter().map(|c| c["item_id"].as_str().unwrap_or("").to_string()).collect();
            if let (Some(b), Some(a)) = (rank_of(&before, &want), rank_of(&after, &want)) {
                n += 1;
                top1_b += usize::from(b == 1);
                top1_a += usize::from(a == 1);
                println!("{case_id} {clause_id}: 候选 {}，期望位次 {b} → {a}", before.len());
            }
        }
    }
    println!("\ngolden 位次样本 n = {n}（单候选 fixture 多数不可测）；top-1 before {top1_b} → after {top1_a}");
}

// ==== B. live 模式 ==========================================================

/// 与 rerank.rs::clause_query 同口径（离线 curl 模式要自己拼查询文本）
fn clause_query(clause: &Value) -> String {
    let title = clause.get("title").and_then(|v| v.as_str()).unwrap_or("");
    let text = clause
        .get("text")
        .and_then(|v| v.as_str())
        .or_else(|| clause.get("content").and_then(|v| v.as_str()))
        .unwrap_or("");
    let keywords = clause
        .get("keywords")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|k| k.as_str()).collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    format!("{title} {text} {keywords}").trim().chars().take(512).collect()
}

#[test]
#[ignore = "需真实 rerank 端点 + 本机 DB：-- --ignored --nocapture（测量件，非门禁）"]
fn rerank_reranking_smoke_on_live_db() {
    // 离线 curl 模式二选一（沙箱不允许本测试二进制直接连网，网络腿由外层 shell 的 curl 承担）：
    //   RERANK_EVAL_DUMP=dir  → 导出每条 {clause_id,title,query,items}，不发请求
    //   RERANK_EVAL_SCORES=dir → 读回 dir/NNN.resp.json（rerank 响应），本地重排对照
    if let Ok(dir) = std::env::var("RERANK_EVAL_DUMP") {
        return dump_candidates(&dir);
    }
    if let Ok(dir) = std::env::var("RERANK_EVAL_SCORES") {
        return score_and_report(&dir);
    }
    let std_id =
        std::env::var("RERANK_EVAL_STANDARD_ID").unwrap_or_else(|_| "STD-GB501502016".into());
    let rpt_id =
        std::env::var("RERANK_EVAL_REPORT_ID").unwrap_or_else(|_| "RPT-洛口主变试验报告6".into());
    let limit: usize =
        std::env::var("RERANK_EVAL_LIMIT").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
    let s = settings();
    let (standard, report, concepts, relations) = load_live(&std_id, &rpt_id);
    let index = build_concept_index(&concepts, &relations);
    let result = prefilter(&PrefilterInput {
        standard: &standard,
        report: &report,
        clause_vector_hits: &HashMap::new(),
        concept_index: Some(&index),
        concept_vector_index: None,
        negative_item_ids: &HashMap::<String, HashSet<String>>::new(),
    });
    println!(
        "live: {std_id} × {rpt_id}（条款 {}，检测项 {}，pairs {}）",
        arr(&standard, "clauses").len(),
        arr(&report, "test_items").len(),
        result.pairs.len()
    );
    let mut out = Shift::new();
    let mut measured = 0usize;
    for pair in &result.pairs {
        if measured >= limit {
            break;
        }
        let clause_id = pair["clause"]["clause_id"].as_str().unwrap_or("?").to_string();
        let cands = arr(pair, "candidates");
        if cands.len() < 2 {
            continue;
        }
        let title = pair["clause"]["title"].as_str().unwrap_or("");
        measure_clause(&format!("  {clause_id} {title}"), &s, &pair["clause"], cands, &mut out)
            .unwrap_or_else(|e| panic!("rerank 调用失败（{clause_id}）: {e}"));
        measured += 1;
    }
    assert!(out.n >= 3, "候选 ≥2 的条款过少（{}），smoke 无信号", out.n);
    println!(
        "\nlive 汇总：条款 {}，top-1 改变 {}/{}（平均位移 {:.2} 位）",
        out.n,
        out.top1_changed,
        out.n,
        out.abs_shift_sum as f64 / out.n as f64
    );
}

/// 用当前设置跑 prefilter，返回带候选的 pairs（最多 limit 条、候选 ≥2）
fn live_pairs(limit: usize) -> Vec<Value> {
    let std_id =
        std::env::var("RERANK_EVAL_STANDARD_ID").unwrap_or_else(|_| "STD-GB501502016".into());
    let rpt_id =
        std::env::var("RERANK_EVAL_REPORT_ID").unwrap_or_else(|_| "RPT-洛口主变试验报告6".into());
    let (standard, report, concepts, relations) = load_live(&std_id, &rpt_id);
    let index = build_concept_index(&concepts, &relations);
    let result = prefilter(&PrefilterInput {
        standard: &standard,
        report: &report,
        clause_vector_hits: &HashMap::new(),
        concept_index: Some(&index),
        concept_vector_index: None,
        negative_item_ids: &HashMap::<String, HashSet<String>>::new(),
    });
    println!(
        "live: {std_id} × {rpt_id}（条款 {}，检测项 {}，pairs {}）",
        arr(&standard, "clauses").len(),
        arr(&report, "test_items").len(),
        result.pairs.len()
    );
    let mut out = Vec::new();
    for pair in &result.pairs {
        if out.len() >= limit {
            break;
        }
        if arr(pair, "candidates").len() < 2 {
            continue;
        }
        out.push(pair.clone());
    }
    assert!(out.len() >= 3, "候选 ≥2 的条款过少（{}），smoke 无信号", out.len());
    out
}

fn dump_candidates(dir: &str) {
    let pairs = live_pairs(
        std::env::var("RERANK_EVAL_LIMIT").ok().and_then(|s| s.parse().ok()).unwrap_or(10),
    );
    std::fs::create_dir_all(dir).expect("创建 dump 目录失败");
    for (i, pair) in pairs.iter().enumerate() {
        let mut items: Vec<Value> = Vec::new();
        for c in arr(pair, "candidates") {
            items.push(json!({
                "item_id": c["item_id"],
                "name": c["name"],
                "doc": format!("{} {}", c["name"].as_str().unwrap_or(""), c["test_method"].as_str().unwrap_or("")).trim().chars().take(512).collect::<String>()
            }));
        }
        let rec = json!({
            "clause_id": pair["clause"]["clause_id"],
            "title": pair["clause"]["title"],
            "query": clause_query(&pair["clause"]),
            "items": items,
        });
        std::fs::write(format!("{dir}/{i:03}.json"), rec.to_string()).expect("dump 写入失败");
    }
    println!("dump 完成：{} 条到 {dir}", pairs.len());
}

fn score_and_report(dir: &str) {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("dump 目录缺失")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .filter(|p| !p.file_name().unwrap().to_string_lossy().contains(".resp.json"))
        .collect();
    files.sort();
    let mut out = Shift::new();
    for f in &files {
        let rec: Value = serde_json::from_str(&std::fs::read_to_string(f).expect("dump 读失败"))
            .expect("dump JSON");
        let resp_path = f.with_file_name(format!(
            "{}.resp.json",
            f.file_name().unwrap().to_string_lossy().replace(".json", "")
        ));
        let Ok(resp_raw) = std::fs::read_to_string(&resp_path) else {
            println!("{}: 缺响应 {}，跳过", rec["clause_id"], resp_path.display());
            continue;
        };
        let resp: Value = serde_json::from_str(&resp_raw).expect("rerank 响应 JSON");
        let mut items: Vec<Value> = arr(&rec, "items");
        let names = |cs: &Vec<Value>| -> Vec<String> {
            cs.iter()
                .map(|c| {
                    format!(
                        "{} {}",
                        c["item_id"].as_str().unwrap_or("?"),
                        c["name"].as_str().unwrap_or("")
                    )
                })
                .collect()
        };
        let before = names(&items);
        // 与 rerank_clause_candidates 同算法：响应序在前，未命中垫尾
        let mut seen = vec![false; items.len()];
        let mut order: Vec<usize> = Vec::with_capacity(items.len());
        for r in arr(&resp, "results") {
            if let Some(idx) = r.get("index").and_then(|v| v.as_u64()) {
                let i = idx as usize;
                if i < items.len() && !seen[i] {
                    seen[i] = true;
                    order.push(i);
                }
            }
        }
        for (i, s) in seen.iter().enumerate() {
            if !s {
                order.push(i);
            }
        }
        let old = std::mem::take(&mut items);
        items = order.into_iter().map(|i| old[i].clone()).collect();
        let after = names(&items);
        let mut changed = 0usize;
        for (i, b) in before.iter().enumerate() {
            changed += after.iter().position(|x| x == b).unwrap_or(i).abs_diff(i);
        }
        out.n += 1;
        out.abs_shift_sum += changed / 2;
        if before.first() != after.first() {
            out.top1_changed += 1;
        }
        println!(
            "  {} {}: 候选 {}\n  before: {}\n  after : {}",
            rec["clause_id"],
            rec["title"].as_str().unwrap_or(""),
            before.len(),
            before[..before.len().min(5)].join(" | "),
            after[..after.len().min(5)].join(" | ")
        );
    }
    assert!(out.n >= 3, "参与重排的条款过少：{}", out.n);
    println!(
        "\nlive(curl) 汇总：条款 {}，top-1 改变 {}/{}（平均位移 {:.2} 位）",
        out.n,
        out.top1_changed,
        out.n,
        out.abs_shift_sum as f64 / out.n as f64
    );
}
