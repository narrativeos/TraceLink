// ============================================================================
// 章节级本体标引（L3）：章节一等公民
// ----------------------------------------------------------------------------
// 每标准一次 LLM 调用：判断各章是否显式声明适配范围（scope_declared 严格性标志）
// + 章节主题概念（复用文档概念清单，不新建）。
// scope_source=declared 的章节在匹配时可作章节级硬门控（可审计）。
// ============================================================================
use serde_json::{json, Value};

use crate::import::{blog, llm, scope};
use crate::prompt_guard::{head, untrusted};

/// 章节结果 schema
pub fn chapters_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "chapters": {
                "type": "array",
                "description": "与输入章节一一对应",
                "items": {
                    "type": "object",
                    "properties": {
                        "chapter_id": { "type": "string" },
                        "title": { "type": "string" },
                        "scope": {
                            "type": ["string", "null"],
                            "description": "该章自身声明的适配范围（仅当章内显式声明，如「本章适用于油浸式变压器」）；无则 null"
                        },
                        "scope_declared": {
                            "type": "boolean",
                            "description": "章内是否显式声明了适配范围（严格性标志）"
                        },
                        "concepts": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "name": {
                                        "type": "string",
                                        "description": "概念名（必须来自文档概念清单；确属新词 ≤8 字）"
                                    },
                                    "parent": {
                                        "type": ["string", "null"],
                                        "description": "新概念的父概念名（来自清单；已有概念或无父则 null）"
                                    }
                                },
                                "required": ["name"]
                            },
                            "description": "本章主题概念（必须来自文档概念清单；确属新词 ≤8 字并给出 parent；无则 []）"
                        },
                        "applies_to": {
                            "type": ["object", "null"],
                            "description": "结构化适用对象（P4c 统一 schema）：该章适用的设备/系统/场景；无显式声明则 null",
                            "properties": {
                                "适用对象": {
                                    "type": ["string", "array"],
                                    "items": { "type": "string" },
                                    "description": "该章适用的对象/范围（每项 2~8 字，可多个）"
                                }
                            }
                        }
                    },
                    "required": ["chapter_id", "scope_declared"]
                }
            }
        },
        "required": ["chapters"]
    })
}

/// 章节抽取 prompt
fn build_prompt(
    std_no: &str,
    std_name: &str,
    chapters: &[Value],
    doc_concepts: &[Value],
) -> String {
    let mut ch_block = String::new();
    for c in chapters {
        let cid = c.get("chapter_id").and_then(|v| v.as_str()).unwrap_or("");
        let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let intro: String = c
            .get("intro")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(300)
            .collect();
        let titles = c
            .get("clause_titles")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            })
            .unwrap_or_default();
        ch_block.push_str(&format!(
            "[{}] {}\n  章首：{}\n  条款：{}\n\n",
            cid, title, intro, titles
        ));
    }
    let concepts_line = doc_concepts
        .iter()
        .filter_map(|c| c.get("name").and_then(|v| v.as_str()))
        .collect::<Vec<_>>()
        .join("、");
    format!(
        "{}\
         标准：{}《{}》\n\n\
         文档概念清单（concepts 必须来自这里）：{}\n\n\
         章节：\n{}\n\
         规则：\n\
         - scope_declared=true 仅当章内文字显式限定适用范围（如「本章适用于…」「本章不适用于…」）；仅按主题分类的章为 false\n\
         - scope 填该章声明的适配范围原文（scope_declared=false 时为 null）\n\
         - concepts 填本章主题概念（concept 名必须来自清单；确属新词 ≤8 字并给出 parent，已有概念或无父则 parent 为 null）；纯程序/引用类章节可为 []\n\
         - applies_to：结构化适用对象（P4c 统一 schema），维度名固定为「适用对象」，标注该章适用的设备/系统/场景（每项 2~8 字，可多个）；仅当 scope_declared=true 时填写，否则 null",
        head("你是标准章节分析引擎。逐章判断：(1) 该章是否显式声明了自身适配范围（scope_declared）；(2) 本章主题涉及哪些概念。"),
        std_no,
        untrusted(std_name),
        untrusted(&concepts_line),
        untrusted(&ch_block)
    )
}

/// 从条款构建章节列表（按 chapter_id 分组，保持文档序；章首=首条正文，条款标题≤5）
/// 使用 derive_chapter_id_incl_appendix：附录条款（A.4.1→A）也纳入章节体系。
/// 每章追踪 level（章标题条款的 level）、seq（文档序）、clause_count、testable_count。
pub fn build_chapter_list(clauses: &[Value]) -> Vec<Value> {
    use crate::import::scope::derive_chapter_id_incl_appendix;
    let mut out: Vec<Value> = Vec::new();
    for c in clauses {
        // 优先用存储的 chapter_id；为空时从 clause_id 反推（含附录）
        let ch_id = match c
            .get("chapter_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            Some(s) => s.to_string(),
            None => {
                let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
                match derive_chapter_id_incl_appendix(cid) {
                    Some(ch) => ch,
                    None => continue,
                }
            }
        };
        let ch_title = c
            .get("chapter_title")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let level = c.get("level").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
        let is_testable = c
            .get("is_testable_item")
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
            == 1
            || c.get("is_testable_item")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        match out.iter_mut().find(|e| e["chapter_id"] == ch_id) {
            Some(e) => {
                if e["clause_titles"].as_array().map(|a| a.len()).unwrap_or(0) < 5 {
                    if let Some(t) = c.get("title").and_then(|v| v.as_str()) {
                        e["clause_titles"].as_array_mut().unwrap().push(json!(t));
                    }
                }
                e["clause_count"] = (e["clause_count"].as_i64().unwrap_or(0) + 1).into();
                if is_testable {
                    e["testable_count"] = (e["testable_count"].as_i64().unwrap_or(0) + 1).into();
                }
            }
            None => {
                let intro: String = c
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(300)
                    .collect();
                out.push(json!({
                    "chapter_id": ch_id,
                    "title": ch_title,
                    "intro": intro,
                    "clause_titles": [c.get("title").and_then(|v| v.as_str()).unwrap_or("")],
                    "level": level,
                    "seq": out.len() as i64 + 1,
                    "clause_count": 1i64,
                    "testable_count": if is_testable { 1i64 } else { 0i64 },
                }));
            }
        }
    }
    // v19: 启发式判定章节可检模式
    //   testable_count > 0 → 'clause'（条款级：每条款是独立试验项）
    //   testable_count == 0 && clause_count > 0 → 'chapter'（章节级：整体是一个要求）
    //   clause_count == 0 → 'none'（不可检）
    for ch in out.iter_mut() {
        let tc = ch["testable_count"].as_i64().unwrap_or(0);
        let cc = ch["clause_count"].as_i64().unwrap_or(0);
        let (is_testable, test_mode) = if tc > 0 {
            (1i64, "clause")
        } else if cc > 0 {
            (1i64, "chapter")
        } else {
            (0i64, "none")
        };
        ch["is_testable"] = is_testable.into();
        ch["test_mode"] = test_mode.into();
    }
    out
}

/// 章节级抽取（LLM 调用）；失败 → Err（调用方非致命处理，有确定性兜底）
/// 本地小模型偶发返回空 chapters 数组（schema 合法但无内容）→ 退避重试，最多 3 次。
pub fn extract_chapters(
    s: &llm::LlmSettings,
    std_no: &str,
    std_name: &str,
    chapters: &[Value],
    doc_concepts: &[Value],
) -> Result<Value, String> {
    if chapters.is_empty() {
        return Ok(json!({ "chapters": [] }));
    }
    let prompt = build_prompt(std_no, std_name, chapters, doc_concepts);
    let mut last_err = String::new();
    for attempt in 0..3u32 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_secs(if attempt == 1 {
                3
            } else {
                6
            }));
        }
        match llm::structured_call(s, None, &prompt, &chapters_schema()) {
            Ok(res) => {
                let out: Vec<Value> = res
                    .get("chapters")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if !out.is_empty() {
                    return Ok(json!({ "chapters": out }));
                }
                last_err = "LLM 返回空 chapters 数组".into();
                blog::log(&format!(
                    "[import] 章节本体标引返回空结果，重试 {}/3",
                    attempt + 1
                ));
            }
            Err(e) => {
                last_err = e;
                blog::log(&format!(
                    "[import] 章节本体标引调用失败，重试 {}/3：{}",
                    attempt + 1,
                    last_err
                ));
            }
        }
    }
    Err(format!("章节本体抽取失败（3 次尝试）: {}", last_err))
}

/// 确定性兜底章节结构：LLM 彻底失败时保证 standard_chapters 不缺失
/// （章节结构来自目录解析，不依赖 LLM；scope/concepts 留空，章节级门控退化为不启用）
pub fn fallback_chapter_result(chapters: &[Value]) -> Value {
    let out: Vec<Value> = chapters
        .iter()
        .map(|c| {
            json!({
                "chapter_id": c.get("chapter_id").cloned().unwrap_or(Value::Null),
                "title": c.get("title").cloned().unwrap_or(Value::Null),
                "scope": Value::Null,
                "scope_declared": false,
                "concepts": [],
                "level": c.get("level").cloned().unwrap_or(json!(1)),
                "seq": c.get("seq").cloned().unwrap_or(json!(0)),
                "clause_count": c.get("clause_count").cloned().unwrap_or(json!(0)),
                "testable_count": c.get("testable_count").cloned().unwrap_or(json!(0)),
                "is_testable": c.get("is_testable").cloned().unwrap_or(json!(0)),
                "test_mode": c.get("test_mode").cloned().unwrap_or(json!("none")),
            })
        })
        .collect();
    json!({ "chapters": out })
}

// 章节本体 backfill — 对已有标准补跑 chapter_onto（导入时该阶段瞬时失败的场景）。
// 编排由「重新标引本体」阶段统一接管；幂等：standard_chapters 已有数据 → 返回 0。
// `force=true`（用户显式重跑）时无视既有章节重新抽取 —— 覆盖写在 register_chapters 的
// 事务里完成，抽取失败则旧章节完整保留（WP-11 C3 先算后删）。
pub fn backfill_chapter_ontology_inner(
    state: &crate::db::DbState,
    standard_id: &str,
    force: bool,
) -> Result<usize, String> {
    // 1) 幂等：已有章节则跳过（force 时不跳）
    if !force {
        let conn = state.lock();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM standard_chapters WHERE standard_id=?1",
                [standard_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if n > 0 {
            return Ok(0);
        }
    }
    // 2) 读取标准元数据（scope_metadata 提供文档概念清单）
    let (std_no, std_name, scope_meta): (String, String, Option<Value>) = {
        let conn = state.lock();
        let row: (String, String, Option<String>) = conn
            .query_row(
                "SELECT standard_no, standard_name, scope_metadata FROM standards WHERE standard_id=?1",
                [standard_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| format!("标准不存在: {}", e))?;
        let sm = row.2.and_then(|s| serde_json::from_str::<Value>(&s).ok());
        (row.0, row.1, sm)
    };
    // 3) 从 clauses 表重建条款清单（与导入时同构）
    let clauses: Vec<Value> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare(
                "SELECT clause_id, title, level, chapter_id, chapter_title, content, is_testable_item
                 FROM clauses WHERE standard_id=?1 ORDER BY clause_id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([standard_id], |r| {
                Ok(json!({
                    "clause_id": r.get::<_, String>(0)?,
                    "title": r.get::<_, String>(1)?,
                    "level": r.get::<_, i64>(2)?,
                    "chapter_id": r.get::<_, Option<String>>(3)?,
                    "chapter_title": r.get::<_, Option<String>>(4)?,
                    "content": r.get::<_, Option<String>>(5)?,
                    "is_testable_item": r.get::<_, i64>(6)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    let chapter_list = build_chapter_list(&clauses);
    if chapter_list.is_empty() {
        return Ok(0);
    }
    // 4) LLM 设置 + 文档概念（来自 scope_metadata）+ 已有概念
    let s = {
        let conn = state.lock();
        llm::load_settings(&conn)?
    };
    let doc_concepts: Vec<Value> = scope_meta
        .as_ref()
        .and_then(|sm| sm.get("concepts").and_then(|v| v.as_array()))
        .cloned()
        .unwrap_or_default();
    let existing_concepts: Vec<Value> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "aliases": row.get::<_, Option<String>>(2)?,
                    "parent_id": row.get::<_, Option<String>>(3)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    // 5) LLM 调用（失败/空结果 → 确定性兜底，保证 standard_chapters 不缺失）
    let mut r = match extract_chapters(&s, &std_no, &std_name, &chapter_list, &doc_concepts) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[backfill] 章节本体抽取失败（{}），回退确定性章节结构", e);
            fallback_chapter_result(&chapter_list)
        }
    };
    if let Some(llm_chapters) = r.get_mut("chapters").and_then(|v| v.as_array_mut()) {
        for lc in llm_chapters.iter_mut() {
            let cid = lc.get("chapter_id").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(src) = chapter_list
                .iter()
                .find(|c| c.get("chapter_id").and_then(|v| v.as_str()) == Some(cid))
            {
                for key in ["level", "seq", "clause_count", "testable_count"] {
                    if let Some(val) = src.get(key) {
                        lc[key] = val.clone();
                    }
                }
            }
        }
    }
    // 6) 写入 DB（覆盖语义）
    let conn = state.lock();
    let mut c = conn;
    let n = register_chapters(&mut c, standard_id, &r, &existing_concepts)?;
    eprintln!(
        "[backfill] 章节本体补全完成: {} {} → {} 章",
        std_no, std_name, n
    );
    Ok(n)
}

#[cfg(test)]
mod real_db_tests {
    use super::*;

    /// 真实库章节本体复现（开发工具）：设 TRACELINK_DB 时，从 clauses 表重建章节清单，
    /// 直接调 extract_chapters 复现导入时 chapter_onto 失败（只读 DB + 一次 LLM 调用，不写库）。
    /// 用法：TRACELINK_DB="$HOME/.TraceLink/tracelink.db" \
    ///       TRACELINK_E2E_STD=STD-QGDW114472024 cargo test chapter_onto_real_db -- --nocapture
    #[test]
    fn test_extract_chapters_real_db_if_env_set() {
        let db_path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB，跳过真实库章节本体复现");
                return;
            }
        };
        let std_id = std::env::var("TRACELINK_E2E_STD")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "STD-QGDW114472024".into());
        let conn = rusqlite::Connection::open(&db_path).expect("无法打开真实 DB");
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;")
            .unwrap();

        let (std_no, std_name): (String, String) = conn
            .query_row(
                "SELECT standard_no, standard_name FROM standards WHERE standard_id=?1",
                [&std_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_else(|e| panic!("标准不存在: {} ({})", std_id, e));
        let s = llm::load_settings(&conn).expect("读取 LLM 设置失败");

        // 从 clauses 表重建与导入时同构的条款 Value（build_chapter_list 所需字段）
        let mut stmt = conn
            .prepare(
                "SELECT clause_id, title, level, chapter_id, chapter_title, content, is_testable_item
                 FROM clauses WHERE standard_id=?1 ORDER BY clause_id",
            )
            .unwrap();
        let clauses: Vec<Value> = stmt
            .query_map([&std_id], |r| {
                Ok(json!({
                    "clause_id": r.get::<_, String>(0)?,
                    "title": r.get::<_, String>(1)?,
                    "level": r.get::<_, i64>(2)?,
                    "chapter_id": r.get::<_, Option<String>>(3)?,
                    "chapter_title": r.get::<_, Option<String>>(4)?,
                    "content": r.get::<_, Option<String>>(5)?,
                    "is_testable_item": r.get::<_, i64>(6)?,
                }))
            })
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        eprintln!(
            "[chapter-repro] {} ({}): {} 条条款",
            std_name,
            std_no,
            clauses.len()
        );

        let chapter_list = build_chapter_list(&clauses);
        eprintln!("[chapter-repro] 章节清单: {} 章", chapter_list.len());
        assert!(!chapter_list.is_empty(), "章节清单为空，无法复现");

        let t0 = std::time::Instant::now();
        match extract_chapters(&s, &std_no, &std_name, &chapter_list, &[]) {
            Ok(r) => {
                let n = r
                    .get("chapters")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                eprintln!(
                    "[chapter-repro] 成功: {} 章，耗时 {:.1}s",
                    n,
                    t0.elapsed().as_secs_f64()
                );
            }
            Err(e) => {
                eprintln!(
                    "[chapter-repro] 复现失败（{}）: {}",
                    t0.elapsed().as_secs_f64(),
                    e
                );
                panic!("extract_chapters 失败: {}", e);
            }
        }
    }

    /// 调试：dump 章节抽取的 LLM 原始返回（排查空 chapters 系统性失败）
    /// 用法：TRACELINK_DB="..." TRACELINK_E2E_STD=STD-QGDW1165112017 cargo test debug_chapter_prompt_raw -- --nocapture
    #[test]
    fn test_debug_chapter_prompt_raw_if_env_set() {
        let db_path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB");
                return;
            }
        };
        let std_id = std::env::var("TRACELINK_E2E_STD")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "STD-QGDW1165112017".into());
        let conn = rusqlite::Connection::open(&db_path).expect("无法打开真实 DB");
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;")
            .unwrap();
        let (std_no, std_name, scope_meta): (String, String, Option<String>) = conn
            .query_row(
                "SELECT standard_no, standard_name, scope_metadata FROM standards WHERE standard_id=?1",
                [&std_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap_or_else(|e| panic!("标准不存在: {}", e));
        let s = llm::load_settings(&conn).expect("读取 LLM 设置失败");
        let mut stmt = conn
            .prepare(
                "SELECT clause_id, title, level, chapter_id, chapter_title, content, is_testable_item
                 FROM clauses WHERE standard_id=?1 ORDER BY clause_id",
            )
            .unwrap();
        let clauses: Vec<Value> = stmt
            .query_map([&std_id], |r| {
                Ok(json!({
                    "clause_id": r.get::<_, String>(0)?,
                    "title": r.get::<_, String>(1)?,
                    "level": r.get::<_, i64>(2)?,
                    "chapter_id": r.get::<_, Option<String>>(3)?,
                    "chapter_title": r.get::<_, Option<String>>(4)?,
                    "content": r.get::<_, Option<String>>(5)?,
                    "is_testable_item": r.get::<_, i64>(6)?,
                }))
            })
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        let chapter_list = build_chapter_list(&clauses);
        let doc_concepts: Vec<Value> = scope_meta
            .as_ref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .and_then(|v| v.get("concepts").and_then(|x| x.as_array()).cloned())
            .unwrap_or_default();
        eprintln!(
            "[debug] {} 章, {} 文档概念, prompt 长度 {} 字符",
            chapter_list.len(),
            doc_concepts.len(),
            build_prompt(&std_no, &std_name, &chapter_list, &doc_concepts).len()
        );
        let prompt = build_prompt(&std_no, &std_name, &chapter_list, &doc_concepts);
        let t0 = std::time::Instant::now();
        match llm::structured_call(&s, None, &prompt, &chapters_schema()) {
            Ok(v) => {
                eprintln!(
                    "[debug] 原始返回（{:.1}s）:\n{}",
                    t0.elapsed().as_secs_f64(),
                    serde_json::to_string_pretty(&v).unwrap_or_default()
                );
            }
            Err(e) => eprintln!(
                "[debug] 调用失败（{:.1}s）: {}",
                t0.elapsed().as_secs_f64(),
                e
            ),
        }
    }

    /// 真实库章节本体 backfill（开发工具）：对缺 standard_chapters 的标准补跑章节标引。
    /// 用法：TRACELINK_DB="$HOME/.TraceLink/tracelink.db" \
    ///       TRACELINK_E2E_STD=STD-QGDW114472024 cargo test backfill_chapter_onto_real_db -- --nocapture
    /// 幂等：已有 standard_chapters 的标准返回 0，不重复调 LLM。
    #[test]
    fn test_backfill_chapter_onto_real_db_if_env_set() {
        let db_path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB，跳过真实库章节 backfill");
                return;
            }
        };
        let std_id = std::env::var("TRACELINK_E2E_STD")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "STD-QGDW114472024".into());
        let conn = rusqlite::Connection::open(&db_path).expect("无法打开真实 DB");
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .unwrap();
        crate::db::schema::migrate(&conn).expect("真实库迁移失败");
        let db = crate::db::DbState {
            conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
        };

        let t0 = std::time::Instant::now();
        let n = backfill_chapter_ontology_inner(&db, &std_id, false)
            .unwrap_or_else(|e| panic!("章节 backfill 失败: {}", e));
        eprintln!(
            "[chapter-backfill] {} → {} 章，耗时 {:.1}s",
            std_id,
            n,
            t0.elapsed().as_secs_f64()
        );

        // 校验
        let (ch, ch_onto): (i64, i64) = {
            let conn = db.lock();
            let ch: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM standard_chapters WHERE standard_id=?1",
                    [&std_id],
                    |r| r.get(0),
                )
                .unwrap();
            let ch_onto: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM chapter_ontology WHERE standard_id=?1",
                    [&std_id],
                    |r| r.get(0),
                )
                .unwrap();
            (ch, ch_onto)
        };
        eprintln!(
            "[chapter-backfill] 校验: standard_chapters={} 行, chapter_ontology={} 行",
            ch, ch_onto
        );
        assert!(ch > 0 || n == 0, "backfill 后 standard_chapters 仍为空");
    }
}

/// DB 写入（finalize 调用）：覆盖语义写 standard_chapters + chapter_ontology；返回章节数
pub fn register_chapters(
    conn: &mut rusqlite::Connection,
    standard_id: &str,
    result: &Value,
    existing_concepts: &[Value],
) -> Result<usize, String> {
    let chapters = result
        .get("chapters")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM standard_chapters WHERE standard_id = ?1",
        [standard_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM chapter_ontology WHERE standard_id = ?1",
        [standard_id],
    )
    .map_err(|e| e.to_string())?;
    // 1) 收集新概念（名称不可解析的），带 LLM 建议父 —— 对齐条款级（章节级也可发现新实体）
    let known = |name: &str| scope::resolve_concept_id(existing_concepts, name).is_some();
    let mut new_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut new_concepts: Vec<Value> = Vec::new();
    for c in &chapters {
        if let Some(concepts) = c.get("concepts").and_then(|v| v.as_array()) {
            for item in concepts {
                // 兼容两种结构：字符串 "name"（旧）或对象 {name, parent}（新）
                let (name, parent) = match item {
                    Value::String(s) => (s.clone(), None),
                    Value::Object(_) => (
                        item.get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        item.get("parent")
                            .and_then(|v| v.as_str())
                            .filter(|p| !p.trim().is_empty()),
                    ),
                    _ => continue,
                };
                let name = name.trim();
                if name.is_empty() || known(name) || !new_seen.insert(name.to_string()) {
                    continue;
                }
                new_concepts.push(json!({ "name": name, "parentId": parent }));
            }
        }
    }
    if !new_concepts.is_empty() {
        let (to_upsert, _props, _entries, _relations) =
            scope::plan_ontology(existing_concepts, &json!({ "concepts": new_concepts }));
        for c in &to_upsert {
            // 真 upsert：REPLACE 会级联删除 concept_relations/review_concept_links 中
            // 引用该概念的关系边（已有概念带 parentId 重标引时触发）
            crate::import::scope::upsert_ontology_concept(
                &tx,
                c.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                c.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                "[]",
                c.get("parentId").and_then(|v| v.as_str()),
                c.get("kind").and_then(|v| v.as_str()),
                "llm",
            )?;
        }
        eprintln!("[ontology] 章节级新概念入库: {} 个", to_upsert.len());
    }
    // 2) 写章节 + 建边（概念 id：已有 / 别名 / 新概念派生，对齐条款级）
    let mut n = 0usize;
    for c in &chapters {
        let cid = c.get("chapter_id").and_then(|v| v.as_str()).unwrap_or("");
        if cid.is_empty() {
            continue;
        }
        let declared = c
            .get("scope_declared")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let scope_src = if declared { "declared" } else { "inherited" };
        let level = c.get("level").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
        let seq = c.get("seq").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let clause_count = c.get("clause_count").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let testable_count = c
            .get("testable_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;
        let is_testable = c.get("is_testable").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let test_mode = c
            .get("test_mode")
            .and_then(|v| v.as_str())
            .unwrap_or("clause")
            .to_string();
        let ch_title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let chapter_role = detect_chapter_role(ch_title);
        tx.execute(
            "INSERT OR REPLACE INTO standard_chapters (standard_id, chapter_id, title, scope, scope_source, level, seq, clause_count, testable_count, is_testable, test_mode, chapter_role)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![
                standard_id,
                cid,
                c.get("title").and_then(|v| v.as_str()),
                c.get("scope").and_then(|v| v.as_str()),
                scope_src,
                level,
                seq,
                clause_count,
                testable_count,
                is_testable,
                test_mode,
                chapter_role,
            ],
        )
        .map_err(|e| e.to_string())?;
        n += 1;
        // 章节主题概念（可复用已有，也可派生新概念 id 建边）
        if let Some(concepts) = c.get("concepts").and_then(|v| v.as_array()) {
            for item in concepts {
                let name = match item {
                    Value::String(s) => s.clone(),
                    Value::Object(_) => item
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    _ => continue,
                };
                let name = name.trim();
                if name.is_empty() {
                    continue;
                }
                let concept_id = scope::resolve_concept_id(existing_concepts, name)
                    .unwrap_or_else(|| scope::concept_id(name));
                tx.execute(
                    "INSERT OR IGNORE INTO chapter_ontology (standard_id, chapter_id, concept_id)
                     VALUES (?1, ?2, ?3)",
                    rusqlite::params![standard_id, cid, concept_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

/// 回填已有标准的章节统计（clause_count / testable_count / seq）
/// 应用启动时调用：仅处理 clause_count=0 的章节（新导入的标准已有正确值）
/// 返回回填的章节数
pub fn backfill_chapter_stats(conn: &mut rusqlite::Connection) -> Result<usize, String> {
    // 找出需要回填的标准（有章节但 clause_count 全为 0）
    let std_ids: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT DISTINCT standard_id FROM standard_chapters WHERE clause_count = 0")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    if std_ids.is_empty() {
        return Ok(0);
    }
    let mut total = 0usize;
    for std_id in &std_ids {
        // 加载该标准的所有条款
        let clauses: Vec<(String, Option<String>, i32, i32)> = {
            let mut stmt = conn
                .prepare(
                    "SELECT clause_id, chapter_id, level, is_testable_item FROM clauses WHERE standard_id = ?1",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([std_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, i32>(2).unwrap_or(1),
                        r.get::<_, i32>(3).unwrap_or(0),
                    ))
                })
                .map_err(|e| e.to_string())?;
            rows.filter_map(|r| r.ok()).collect()
        };
        // 用 build_chapter_list 逻辑重新计算统计
        let clause_values: Vec<Value> = clauses
            .iter()
            .map(|(cid, ch_id, level, testable)| {
                json!({
                    "clause_id": cid,
                    "chapter_id": ch_id,
                    "level": level,
                    "is_testable_item": testable,
                })
            })
            .collect();
        let chapter_list = build_chapter_list(&clause_values);
        // 更新 DB
        for ch in &chapter_list {
            let cid = ch.get("chapter_id").and_then(|v| v.as_str()).unwrap_or("");
            if cid.is_empty() {
                continue;
            }
            let seq = ch.get("seq").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let clause_count = ch.get("clause_count").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let testable_count = ch
                .get("testable_count")
                .and_then(|v| v.as_i64())
                .unwrap_or(0) as i32;
            let level = ch.get("level").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            let is_testable = ch.get("is_testable").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let test_mode = ch
                .get("test_mode")
                .and_then(|v| v.as_str())
                .unwrap_or("clause")
                .to_string();
            conn.execute(
                "UPDATE standard_chapters SET seq=?3, clause_count=?4, testable_count=?5, level=?6, is_testable=?7, test_mode=?8 WHERE standard_id=?1 AND chapter_id=?2",
                rusqlite::params![std_id, cid, seq, clause_count, testable_count, level, is_testable, test_mode],
            )
            .map_err(|e| e.to_string())?;
            total += 1;
        }
    }
    if total > 0 {
        eprintln!("[TraceLink] 章节统计回填: {} 个章节已更新", total);
    }
    Ok(total)
}

/// 回填已有条款/章节的角色标注（v22 迁移后，旧数据 clause_role/chapter_role 为 'general'）
pub fn backfill_clause_roles(conn: &mut rusqlite::Connection) -> Result<(usize, usize), String> {
    // 1. 回填条款角色
    let clause_count: usize = {
        let mut stmt = conn
            .prepare("SELECT clause_id, title, COALESCE(content, '') FROM clauses WHERE clause_role IS NULL OR clause_role = 'general'")
            .map_err(|e| e.to_string())?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        let mut n = 0usize;
        for (clause_id, title, content) in &rows {
            let role = detect_clause_role(title, content);
            if role != "general" {
                conn.execute(
                    "UPDATE clauses SET clause_role = ?1 WHERE clause_id = ?2",
                    rusqlite::params![role, clause_id],
                )
                .map_err(|e| e.to_string())?;
                n += 1;
            }
        }
        n
    };

    // 2. 回填章节角色
    let chapter_count: usize = {
        // standard_chapters 可能不存在（极旧 DB）
        let has_table: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='standard_chapters'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            > 0;
        if !has_table {
            return Ok((clause_count, 0));
        }
        let mut stmt = conn
            .prepare("SELECT rowid, title FROM standard_chapters WHERE chapter_role IS NULL OR chapter_role = 'general'")
            .map_err(|e| e.to_string())?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        let mut n = 0usize;
        for (rowid, title) in &rows {
            let role = detect_chapter_role(title);
            if role != "general" {
                conn.execute(
                    "UPDATE standard_chapters SET chapter_role = ?1 WHERE rowid = ?2",
                    rusqlite::params![role, rowid],
                )
                .map_err(|e| e.to_string())?;
                n += 1;
            }
        }
        n
    };

    if clause_count > 0 || chapter_count > 0 {
        eprintln!(
            "[TraceLink] 角色标注回填: {} 条款 + {} 章节",
            clause_count, chapter_count
        );
    }
    Ok((clause_count, chapter_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clause(cid: &str, ch_id: &str, ch_title: &str, title: &str, content: &str) -> Value {
        json!({
            "clause_id": cid,
            "chapter_id": ch_id,
            "chapter_title": ch_title,
            "title": title,
            "content": content,
        })
    }

    #[test]
    fn test_build_chapter_list_groups() {
        let clauses = vec![
            clause(
                "7.1",
                "7",
                "试验",
                "试验一般规定",
                "本章适用于油浸式变压器。",
            ),
            clause("7.2", "7", "试验", "绝缘电阻", "x"),
            clause("7.3", "7", "试验", "耐压", "x"),
            clause("7.4", "7", "试验", "油化", "x"),
            clause("7.5", "7", "试验", "更多", "x"),
            clause("7.6", "7", "试验", "再更多", "x"),
            clause("8.1", "8", "验收", "验收", "y"),
        ];
        let list = build_chapter_list(&clauses);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["chapter_id"], "7");
        assert_eq!(list[0]["title"], "试验");
        assert_eq!(list[0]["intro"], "本章适用于油浸式变压器。");
        // 条款标题 ≤5
        assert_eq!(list[0]["clause_titles"].as_array().unwrap().len(), 5);
        assert_eq!(list[1]["chapter_id"], "8");
    }

    #[test]
    fn test_build_chapter_list_skips_no_chapter() {
        // 前置部分合成 ID（A-01）无法反推章节 → 跳过
        let clauses = vec![json!({"clause_id": "A-01", "title": "封面", "content": "x"})];
        assert!(build_chapter_list(&clauses).is_empty());
    }

    #[test]
    fn test_build_chapter_list_derives_from_clause_id() {
        // 无 chapter_id 字段时从 clause_id 反推（含附录）
        let clauses = vec![
            json!({"clause_id": "3.1", "title": "绝缘电阻", "content": "x", "level": 2}),
            json!({"clause_id": "A.1", "title": "附录A条款", "content": "y", "level": 2}),
        ];
        let list = build_chapter_list(&clauses);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["chapter_id"], "3");
        assert_eq!(list[1]["chapter_id"], "A");
        // 统计字段
        assert_eq!(list[0]["clause_count"], 1);
        assert_eq!(list[0]["seq"], 1);
        assert_eq!(list[1]["seq"], 2);
    }

    #[test]
    fn test_extract_chapters_empty() {
        let s = llm::LlmSettings {
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            temperature: 0.0,
            enable_thinking: false,
            embedding_base_url: String::new(),
            embedding_api_key: String::new(),
            embedding_model: String::new(),
            rerank_base_url: String::new(),
            rerank_api_key: String::new(),
            rerank_model: String::new(),
            vector_top_k: 10,
            vector_min_score: 0.5,
        };
        let r = extract_chapters(&s, "GB/T 1", "测试", &[], &[]).unwrap();
        assert_eq!(r["chapters"].as_array().unwrap().len(), 0);
    }
}

// ============================================================================
// 条款/章节角色启发式检测（v22）
// ============================================================================

/// 从条款标题+内容启发式检测角色
pub fn detect_clause_role(title: &str, content: &str) -> &'static str {
    let text = format!("{} {}", title, content);

    // criterion: 含限值/判据关键词
    if text.contains("不应超过")
        || text.contains("不得大于")
        || text.contains("应不小于")
        || text.contains("应大于")
        || text.contains("不超过")
        || text.contains("不低于")
        || text.contains("≤")
        || text.contains("≥")
        || text.contains("范围内")
        || text.contains("合格判据")
        || text.contains("判定")
        || text.contains("验收")
    {
        return "criterion";
    }

    // method: 含方法/测量关键词
    if text.contains("法测量")
        || text.contains("法测试")
        || text.contains("采用")
        || text.contains("试验方法")
        || text.contains("测量方法")
        || text.contains("测试方法")
        || text.contains("用直流")
        || text.contains("用交流")
        || text.contains("按.*法")
    {
        return "method";
    }

    // applicability: 含条件/范围关键词
    if text.contains("适用于")
        || text.contains("当") && text.contains("时")
        || text.contains("额定") && (text.contains("以上") || text.contains("以下"))
        || text.contains("仅用于")
        || text.contains("条件下")
    {
        return "applicability";
    }

    // reference: 含引用关键词
    if text.contains("按 GB")
        || text.contains("按 IEC")
        || text.contains("参照")
        || text.contains("参见")
        || text.contains("符合") && text.contains("标准")
        || text.contains("GB/T")
        || text.contains("IEC ")
    {
        return "reference";
    }

    // definition: 含定义句式
    if text.contains("是指")
        || text.contains("定义为")
        || text.contains("称为")
        || text.contains("术语")
    {
        return "definition";
    }

    // reporting: 含报告要求
    if text.contains("应在报告中")
        || text.contains("报告应")
        || text.contains("记录") && text.contains("结果")
        || text.contains("注明")
    {
        return "reporting";
    }

    // procedure: 含步骤
    if text.contains("首先")
        || text.contains("然后")
        || text.contains("接着")
        || text.contains("步骤")
        || text.contains("依次")
    {
        return "procedure";
    }

    // subject: 标题是名词短语（检测对象关键词，无动词/限值）
    let title_only = title;
    if (title_only.contains("电阻")
        || title_only.contains("电压")
        || title_only.contains("电流")
        || title_only.contains("温度")
        || title_only.contains("绝缘")
        || title_only.contains("油化")
        || title_only.contains("色谱")
        || title_only.contains("变比")
        || title_only.contains("阻抗")
        || title_only.contains("绕组")
        || title_only.contains("铁心")
        || title_only.contains("套管"))
        && !title_only.contains("应")
        && !title_only.contains("不得")
        && !title_only.contains("超过")
    {
        return "subject";
    }

    "general"
}

/// 从章节标题启发式检测角色
pub fn detect_chapter_role(title: &str) -> &'static str {
    let t = title.to_lowercase();
    if t.contains("范围") || t.contains("scope") {
        return "scope";
    }
    if t.contains("引用") || t.contains("参考文件") {
        return "normative_refs";
    }
    if t.contains("术语") || t.contains("定义") {
        return "terms";
    }
    if t.contains("试验") || t.contains("测试") || t.contains("检验") {
        return "test";
    }
    if t.contains("检查") || t.contains("验收") {
        return "inspection";
    }
    if t.contains("附录") || t.contains("appendix") {
        return "appendix";
    }
    if t.contains("设计") || t.contains("结构") {
        return "design";
    }
    "general"
}

#[cfg(test)]
mod role_tests {
    use super::*;

    #[test]
    fn test_criterion() {
        assert_eq!(
            detect_clause_role("绕组电阻", "相互间差别不应超过其最小值的2%"),
            "criterion"
        );
        assert_eq!(
            detect_clause_role("绝缘电阻", "应不小于1000MΩ"),
            "criterion"
        );
    }

    #[test]
    fn test_method() {
        assert_eq!(
            detect_clause_role("直流电阻测量", "用直流电桥法测量各相绕组电阻"),
            "method"
        );
    }

    #[test]
    fn test_subject() {
        assert_eq!(detect_clause_role("绕组直流电阻", ""), "subject");
        assert_eq!(detect_clause_role("铁心接地电流", ""), "subject");
    }

    #[test]
    fn test_chapter() {
        assert_eq!(detect_chapter_role("9 试验"), "test");
        assert_eq!(detect_chapter_role("1 范围"), "scope");
        assert_eq!(detect_chapter_role("附录A 油色谱分析"), "appendix");
    }
}

#[cfg(test)]
mod register_chapters_tests {
    use super::*;

    fn setup_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ontology_concepts (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, aliases TEXT,
                parent_id TEXT, kind TEXT, source TEXT
            );
            CREATE TABLE standard_chapters (
                standard_id TEXT NOT NULL, chapter_id TEXT NOT NULL,
                title TEXT, scope TEXT, scope_source TEXT,
                level INTEGER, seq INTEGER, clause_count INTEGER,
                testable_count INTEGER, is_testable INTEGER, test_mode TEXT,
                chapter_role TEXT,
                PRIMARY KEY (standard_id, chapter_id)
            );
            CREATE TABLE chapter_ontology (
                standard_id TEXT NOT NULL, chapter_id TEXT NOT NULL, concept_id TEXT NOT NULL,
                PRIMARY KEY (standard_id, chapter_id, concept_id)
            );",
        )
        .unwrap();
        conn
    }

    /// 章节级可发现新实体：新概念入库 + 章节边（对齐条款级行为）
    #[test]
    fn test_chapter_creates_new_concept_and_edges() {
        let mut conn = setup_db();
        // 预置已有概念「变压器」
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, aliases, parent_id, kind, source)
             VALUES ('c-变压器', '变压器', '[]', NULL, 'entity', 'llm')",
            [],
        )
        .unwrap();
        let existing: Vec<Value> = vec![json!({
            "id": "c-变压器", "name": "变压器", "aliases": "[]", "parent_id": null
        })];

        // LLM 结果：章节 5 主题概念 = 已有「变压器」+ 新概念「铁心夹件」（parent=变压器）
        let result = json!({
            "chapters": [{
                "chapter_id": "5",
                "title": "铁心与夹件",
                "scope_declared": false,
                "concepts": [
                    { "name": "变压器", "parent": null },
                    { "name": "铁心夹件", "parent": "变压器" }
                ]
            }]
        });

        let n = register_chapters(&mut conn, "STD-TEST", &result, &existing).unwrap();
        assert_eq!(n, 1);

        // 新概念「铁心夹件」已入库，且挂到已有父「变压器」下
        let (new_id, parent): (String, Option<String>) = conn
            .query_row(
                "SELECT id, parent_id FROM ontology_concepts WHERE name = '铁心夹件'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(new_id, "c-铁心夹件");
        assert_eq!(parent.as_deref(), Some("c-变压器"));

        // 章节边：既有「变压器」也有新概念「铁心夹件」
        let edges: Vec<String> = {
            let mut stmt = conn
                .prepare(
                    "SELECT concept_id FROM chapter_ontology
                     WHERE standard_id='STD-TEST' AND chapter_id='5' ORDER BY concept_id",
                )
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .filter_map(|x| x.ok())
                .collect()
        };
        assert_eq!(
            edges,
            vec!["c-变压器".to_string(), "c-铁心夹件".to_string()]
        );
    }

    /// 向后兼容：concepts 为字符串数组（旧格式）时，新词同样能建节点 + 建边
    #[test]
    fn test_chapter_backward_compat_string_concepts() {
        let mut conn = setup_db();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, aliases, parent_id, kind, source)
             VALUES ('c-绝缘', '绝缘', '[]', NULL, 'entity', 'llm')",
            [],
        )
        .unwrap();
        let existing: Vec<Value> = vec![json!({
            "id": "c-绝缘", "name": "绝缘", "aliases": "[]", "parent_id": null
        })];
        let result = json!({
            "chapters": [{
                "chapter_id": "3",
                "title": "绝缘",
                "scope_declared": false,
                "concepts": ["绝缘", "新词X"]
            }]
        });
        let n = register_chapters(&mut conn, "STD-TEST", &result, &existing).unwrap();
        assert_eq!(n, 1);
        // 字符串格式：既有「绝缘」也有新词「新词X」两条边
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM chapter_ontology WHERE standard_id='STD-TEST' AND chapter_id='3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cnt, 2);
        // 新词已建节点
        let has_new: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM ontology_concepts WHERE name='新词X'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has_new, 1);
    }
}
