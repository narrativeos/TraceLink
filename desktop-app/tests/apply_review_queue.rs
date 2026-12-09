// ============================================================================
// 复核队列应用器（review-queue.mjs 的后半程，测量件性质：#[ignore] 不入门禁）
// ----------------------------------------------------------------------------
// 读 tests/review-queue/<alignment>.json 里人填好的 decision，逐条落库：
//   confirm      → mappings.review_status=confirmed + save_review_feedback_impl
//                  （生产 A2 沉淀路径：概念边/标引 + review_provenance 溯源）
//   reject       → mappings.review_status=rejected   + save_review_feedback_impl(reject)
//                  （负样本进 review_provenance，反哺概念路负例）
//   no_match     → 仅溯源：review_provenance action='no_match'（item_id 空）。
//                  独立 action 词，export-golden 的 confirm 正例查询不会误收。
//   item:<id>    → 已配对条目走 change_mapping_impl 改配；未匹配条目插映射 +
//                  confirm 沉淀。
// 身份：REVIEWER 环境变量优先（人工复核署名）；未设则用会话自声明 operator（空则 NULL，不冒充——红线 R-I8）。
//
// 运行（仓库根，路径必须绝对：cargo 测试的 CWD 是 src-tauri）：
//   REVIEW_QUEUE_FILE="$PWD/tests/review-queue/xxx.json" \
//     [REVIEWER=你的署名] \
//     cargo test --manifest-path src-tauri/Cargo.toml --test apply_review_queue -- --ignored --nocapture
// 落库后重导 golden：node scripts/eval/export-golden.mjs <std> <rpt>
// ============================================================================
use rusqlite::Connection;
use serde_json::{json, Value};

fn db_path() -> String {
    std::env::var("TRACELINK_DB")
        .or_else(|_| std::env::var("HOME").map(|h| format!("{h}/.TraceLink/tracelink.db")))
        .expect("TRACELINK_DB / HOME 均不可用")
}

fn text(conn: &Connection, sql: &str, arg: &str) -> Option<String> {
    conn.query_row(sql, rusqlite::params![arg], |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
}

#[test]
#[ignore = "会写库：先填 review-queue JSON，再 --ignored 运行"]
fn apply_review_queue_decisions() {
    let file = std::env::var("REVIEW_QUEUE_FILE")
        .expect("请通过 REVIEW_QUEUE_FILE 指向填好的 tests/review-queue/<id>.json");
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("队列文件读取失败"))
            .expect("队列 JSON 解析失败");
    let aid = doc["alignment_id"].as_str().expect("缺 alignment_id");
    let mut conn = Connection::open(db_path()).expect("DB 打开失败");
    let operator = std::env::var("REVIEWER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| text(&conn, "SELECT operator FROM sessions WHERE alignment_id=?1", aid));
    if operator.is_none() {
        println!(
            "提示：REVIEWER 未设且会话无 operator，reviewer 将为 NULL（可设 REVIEWER=署名 重跑）"
        );
    } else {
        println!("署名（reviewer）：{}", operator.as_deref().unwrap());
    }
    let report_id = text(&conn, "SELECT report_id FROM sessions WHERE alignment_id=?1", aid);
    let entries = doc["entries"].as_array().cloned().unwrap_or_default();

    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    let mut errors: Vec<String> = Vec::new();
    for e in &entries {
        let decision = e["decision"].as_str().unwrap_or("").trim().to_string();
        if decision.is_empty() {
            *counts.entry("skipped".into()).or_default() += 1;
            continue;
        }
        let sid = e["standard_id"].as_str().unwrap_or("");
        let cid = e["clause_id"].as_str().unwrap_or("");
        let kind = e["kind"].as_str().unwrap_or("");
        let old_item = e["item_id"].as_str().unwrap_or("");
        let note = Some("批量复核队列");
        let r: Result<(), String> = match decision.as_str() {
            "confirm" | "reject" => {
                if kind == "mapping" && !old_item.is_empty() {
                    let st = if decision == "confirm" { "confirmed" } else { "rejected" };
                    let n = trace_core::db::sessions::update_mapping_review_impl(
                        &conn, aid, sid, cid, old_item, st, operator.as_deref(), note,
                    )
                    .map(|_| ());
                    if let Err(err) = n {
                        Err(err)
                    } else {
                        trace_core::db::ontology::review::save_review_feedback_impl(
                            &mut conn,
                            aid,
                            sid,
                            cid,
                            report_id.as_deref(),
                            old_item,
                            &decision,
                            operator.as_deref(),
                            note,
                        )
                        .map(|_| ())
                    }
                } else {
                    Err("confirm/reject 只适用于已配对条目（mapping）".into())
                }
            }
            "no_match" => conn
                .execute(
                    "INSERT INTO review_provenance (id, alignment_id, standard_id, clause_id, report_id, item_id, action, target_type, target_ref, reviewer, note, confidence)
                     VALUES (lower(hex(randomblob(16))), ?1, ?2, ?3, ?4, NULL, 'no_match', 'clause', ?5, ?6, ?7, 1.0)",
                    rusqlite::params![aid, sid, cid, report_id, cid, operator, note],
                )
                .map(|_| ())
                .map_err(|e| e.to_string()),
            d if d.starts_with("item:") => {
                let new_item = d.trim_start_matches("item:").trim();
                if new_item.is_empty() {
                    Err("item:<id> 缺 id".into())
                } else if kind == "mapping" && !old_item.is_empty() {
                    trace_core::db::sessions::change_mapping_impl(
                        &conn,
                        aid,
                        sid,
                        cid,
                        old_item,
                        new_item,
                        operator.as_deref(),
                        note,
                    )
                    .map(|_| ())
                } else {
                    // 未匹配条款首次配对：与 change_mapping_impl 的「加新对」列一致
                    conn.execute(
                        "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, match_type, confidence, match_evidence, review_status, reviewer, reviewed_at, review_note)
                         VALUES (?1,?2,?3,?4,'manual','high',?5,'confirmed',?6,datetime('now'),?7)",
                        rusqlite::params![
                            aid,
                            sid,
                            cid,
                            new_item,
                            json!({"source": "manual", "note": "批量复核队列·首次配对"}).to_string(),
                            operator,
                            note
                        ],
                    )
                    .map(|_| ())
                    .map_err(|e| e.to_string())
                    .and_then(|()| {
                        trace_core::db::ontology::review::save_review_feedback_impl(
                            &mut conn,
                            aid,
                            sid,
                            cid,
                            report_id.as_deref(),
                            new_item,
                            "confirm",
                            operator.as_deref(),
                            note,
                        )
                        .map(|_| ())
                    })
                }
            }
            other => Err(format!("无法识别的 decision: {other}")),
        };
        match r {
            Ok(()) => *counts.entry(decision).or_default() += 1,
            Err(err) => errors.push(format!(
                "{} {} → {decision}: {err}",
                e["kind"].as_str().unwrap_or("?"),
                cid
            )),
        }
    }

    println!("复核队列应用（{}）：", file);
    for (k, v) in &counts {
        println!("  {k}: {v}");
    }
    if !errors.is_empty() {
        println!("失败 {} 条：", errors.len());
        for x in &errors {
            println!("  {x}");
        }
    }
    let applied: usize = counts.iter().filter(|(k, _)| *k != "skipped").map(|(_, v)| v).sum();
    if applied == 0 && errors.is_empty() {
        println!("未做任何修改：所有条目 decision 为空（干跑/未填队列）。填好 decision 后重跑本命令即落库。");
        return;
    }
    assert!(errors.is_empty(), "存在应用失败的条目（见上）");
    println!("下一步：node scripts/eval/export-golden.mjs <standard_id> <report_id> 重导 golden");
}
