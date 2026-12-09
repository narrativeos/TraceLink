// ============================================================================
// 条款级本体标引（L4）：可测条款 → 概念/属性 谓词边
// ----------------------------------------------------------------------------
// 批处理 + 批级 checkpoint（仿 annotate）；只抽 is_testable_item=1 的条款。
// prompt 注入「文档门控概念 digest」：本文档概念（必含）+ 已有本体（全量/检索）。
// 新概念解析复用 plan_ontology 自维护（建节点/插中间/防环）。失败非致命。
// ============================================================================
use serde_json::{json, Value};
use std::time::Instant;

use crate::import::{blog, llm, scope};
use crate::prompt_guard::{head, untrusted};

/// 写条款本体标引状态（v30）。**调用方一律走 `finalize_clause_onto_status`**（WP-11 C2）：
/// 状态必须由库内实况（可测条款数 + 标引边数）推出，不得由调用方自述，
/// 否则重新导入的 FK 级联清空后，旧 'done' 会永久残留（详见该函数注释与文末门禁测试）。
pub fn set_clause_onto_status(conn: &mut rusqlite::Connection, standard_id: &str, status: &str) {
    let _ = conn.execute(
        "UPDATE standards SET clause_onto_status=?1 WHERE standard_id=?2",
        rusqlite::params![status, standard_id],
    );
}

/// WP-11 C2 终检：条款本体标引状态的**唯一判定点**（与报告侧 A/B 段终检同构）。
/// 判据是数据而非调用方的自述：
///   - 无可测条款 → 'empty'（0 边是真实状态，不能报 failed，否则重跑无意义）
///   - 有可测条款且无边 → 'failed'
///   - 有可测条款且有边 → 'done'
///
/// 「有可测条款却 0 边」正是重新导入 `DELETE FROM clauses` 触发 FK 级联清空后的残留现场：
/// 旧状态 done 不会自己变，必须由本函数拉回 failed，详情徽标与「重新标引」据此提示。
pub fn finalize_clause_onto_status(
    conn: &mut rusqlite::Connection,
    standard_id: &str,
) -> &'static str {
    let testable: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM clauses WHERE standard_id=?1 AND is_testable_item=1",
            [standard_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let edges: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM clause_ontology WHERE standard_id=?1",
            [standard_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let status = if testable == 0 {
        "empty"
    } else if edges == 0 {
        "failed"
    } else {
        "done"
    };
    set_clause_onto_status(conn, standard_id, status);
    status
}

pub const BATCH_SIZE: usize = 8;
/// 条款正文注入 prompt 的截断长度
const CONTENT_LEN: usize = 400;

/// 批结果 schema：每条款一组谓词边
pub fn batch_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "links": {
                "type": "array",
                "description": "与输入条款一一对应的本体标引（无明确概念关联的条款 links 为 []）",
                "items": {
                    "type": "object",
                    "properties": {
                        "clause_id": { "type": "string" },
                        "links": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "concept": {
                                        "type": "string",
                                        "description": "概念名（必须来自概念清单；确属新词 ≤8 字）"
                                    },
                                    "parent": {
                                        "type": ["string", "null"],
                                        "description": "新概念的父概念名（来自概念清单；已有概念或无父则 null）"
                                    },
                                    "property": {
                                        "type": ["string", "null"],
                                        "description": "条款约束的属性名（纯适用性无属性则 null）"
                                    },
                                    "value": {
                                        "type": ["string", "null"],
                                        "description": "属性值/限值（如 \"≤750kV\"），无则 null"
                                    },
                                    "relation": {
                                        "type": "string",
                                        "enum": ["applies_to", "constrains"],
                                        "description": "constrains=对概念某属性给出量化/定性要求；applies_to=条款整体适用于该概念"
                                    }
                                },
                                "required": ["concept", "relation"]
                            }
                        }
                    },
                    "required": ["clause_id", "links"]
                }
            }
        },
        "required": ["links"]
    })
}

/// 标引 prompt
fn build_prompt(std_no: &str, std_name: &str, digest: &str, batch: &[Value]) -> String {
    let mut clauses_block = String::new();
    for c in batch {
        let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let content: String = c
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(CONTENT_LEN)
            .collect();
        let test_req = c
            .get("test_requirement")
            .filter(|v| v.is_object())
            .and_then(|v| {
                v.get("item_name")
                    .and_then(|x| x.as_str())
                    .map(|n| format!("（检测项：{}）", n))
            })
            .unwrap_or_default();
        clauses_block.push_str(&format!("[{}] {}{}\n{}\n\n", cid, title, test_req, content));
    }
    format!(
        "{}标准：{}《{}》\n\n\
         概念清单（concept 必须来自这里；确属新词 ≤8 字，并给出 parent）：\n{}\n\n\
         条款：\n{}\n\
         规则：\n\
         - relation=constrains：条款对某概念的某属性给出量化/定性要求（有限值/判定口径），填 property，尽量填 value（引用原文限值）\n\
         - relation=applies_to：条款整体适用于某概念（无具体属性约束），property/value 为 null\n\
         - 一条条款可关联多个概念（多组 link）；无明确概念关联的条款 links 为 []\n\
         - concept 名必须与清单一致（复用），不要造同义重复概念",
        head("你是条款级本体标引引擎。判断每条可测条款适用于哪些本体概念、约束了哪个概念的哪个属性。"),
        std_no,
        untrusted(std_name),
        untrusted(digest),
        untrusted(&clauses_block)
    )
}

/// ⚠️ 锁纪律：大本体时内部经 smart_digest 有阻塞式 embedding HTTP 调用，
/// 调用方**不得持有全局 DB 锁**（maintenance worker / 导入管线请用 build_clause_digest_state）。
/// 文档门控概念 digest：本文档概念（必含，去重）+ 已有本体（小全量 / 大检索）
pub fn build_clause_digest(
    s: &llm::LlmSettings,
    conn: &rusqlite::Connection,
    existing_concepts: &[Value],
    doc_concepts: &[Value],
    query_text: &str,
) -> String {
    let existing_names: std::collections::HashSet<String> = existing_concepts
        .iter()
        .filter_map(|c| c.get("name").and_then(|v| v.as_str()).map(String::from))
        .collect();
    // 本文档概念行（跳过已在本体中的）
    let mut doc_lines: Vec<String> = Vec::new();
    for c in doc_concepts {
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() || existing_names.contains(name) {
            continue;
        }
        let parent = c
            .get("parent")
            .and_then(|v| v.as_str())
            .filter(|p| !p.is_empty());
        match parent {
            Some(p) => doc_lines.push(format!("  {}（父：{}）", name, p)),
            None => doc_lines.push(name.to_string()),
        }
    }
    let base = if existing_concepts.len() <= scope::FULL_DIGEST_LIMIT {
        scope::ontology_digest(existing_concepts)
    } else {
        scope::smart_digest(s, conn, existing_concepts, query_text)
    };
    if doc_lines.is_empty() {
        return base;
    }
    format!(
        "本文档概念：\n{}\n已有本体：\n{}",
        doc_lines.join("\n"),
        base
    )
}

/// 无锁版：文档门控概念 digest（大本体时 embedding HTTP 在锁外，
/// maintenance worker / 导入管线用；旧 build_clause_digest 不得在全局 DB 锁内调用）
pub fn build_clause_digest_state(
    s: &llm::LlmSettings,
    state: &crate::db::DbState,
    existing_concepts: &[Value],
    doc_concepts: &[Value],
    query_text: &str,
) -> String {
    let existing_names: std::collections::HashSet<String> = existing_concepts
        .iter()
        .filter_map(|c| c.get("name").and_then(|v| v.as_str()).map(String::from))
        .collect();
    let mut doc_lines: Vec<String> = Vec::new();
    for c in doc_concepts {
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() || existing_names.contains(name) {
            continue;
        }
        let parent = c
            .get("parent")
            .and_then(|v| v.as_str())
            .filter(|p| !p.is_empty());
        match parent {
            Some(p) => doc_lines.push(format!("  {}（父：{}）", name, p)),
            None => doc_lines.push(name.to_string()),
        }
    }
    let base = if existing_concepts.len() <= scope::FULL_DIGEST_LIMIT {
        scope::ontology_digest(existing_concepts)
    } else {
        scope::smart_digest_state(s, state, existing_concepts, query_text)
    };
    if doc_lines.is_empty() {
        return base;
    }
    format!(
        "本文档概念：\n{}\n已有本体：\n{}",
        doc_lines.join("\n"),
        base
    )
}

/// 逐批实时生长：从单批 LLM 结果中提取新概念并立即入库。
/// 返回 (新建概念数, 新建概念 ID 列表)（0 表示本批无新概念，调用方可据此决定是否刷新 digest）
pub fn register_batch_concepts(
    conn: &mut rusqlite::Connection,
    existing_concepts: &[Value],
    links: &[Value],
) -> Result<(usize, Vec<String>), String> {
    let known = |name: &str| scope::resolve_concept_id(existing_concepts, name).is_some();
    let mut new_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut new_concepts: Vec<Value> = Vec::new();
    for item in links {
        for l in item
            .get("links")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let name = l
                .get("concept")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if name.is_empty() || known(name) || !new_seen.insert(name.to_string()) {
                continue;
            }
            let parent = l
                .get("parent")
                .and_then(|v| v.as_str())
                .filter(|p| !p.trim().is_empty());
            new_concepts.push(json!({ "name": name, "parentId": parent }));
        }
    }
    if new_concepts.is_empty() {
        return Ok((0, Vec::new()));
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let (to_upsert, _props, _entries, _relations) =
        scope::plan_ontology(existing_concepts, &json!({ "concepts": new_concepts }));
    let mut changed_ids: Vec<String> = Vec::new();
    for c in &to_upsert {
        let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
        crate::import::scope::upsert_ontology_concept(
            &tx,
            id,
            c.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            "[]",
            c.get("parentId").and_then(|v| v.as_str()),
            c.get("kind").and_then(|v| v.as_str()),
            "llm",
        )?;
        if !id.is_empty() {
            changed_ids.push(id.to_string());
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    eprintln!("[ontology] 逐批新概念入库: {} 个", to_upsert.len());
    Ok((to_upsert.len(), changed_ids))
}

/// 批处理主循环（仿 run_annotate；links 允许为空，无 validate/重试轮）
/// 返回全部批结果数组（每项 {clause_id, links:[...]}）；取消 → Err("cancelled")
/// 容错：单批 LLM 失败不中断整体，跳过该批继续；仅全部批次均失败时返回 Err。
/// 逐批实时生长：每批 LLM 成功后调用 on_batch_links，若返回 Some(new_digest) 则更新后续批次的 prompt。
#[allow(clippy::too_many_arguments)]
pub fn run_clause_onto(
    s: &llm::LlmSettings,
    std_no: &str,
    std_name: &str,
    digest: &mut String,
    clauses: &[Value],
    get_batch_result: impl Fn(usize) -> Option<Vec<Value>>,
    save_batch_result: impl Fn(usize, &Value),
    is_cancelled: impl Fn() -> bool,
    mut on_batch: impl FnMut(usize, usize, f64),
    mut on_batch_links: impl FnMut(usize, &[Value]) -> Option<String>,
) -> Result<Vec<Value>, String> {
    let batches = chunk(clauses.to_vec(), BATCH_SIZE);
    let total = batches.len();
    let mut results: Vec<Value> = Vec::new();
    let mut failed_count: usize = 0;
    let mut first_err: Option<String> = None;
    for (idx, batch) in batches.iter().enumerate() {
        if is_cancelled() {
            return Err("cancelled".into());
        }
        let t0 = Instant::now();
        let batch_links = if let Some(saved) = get_batch_result(idx) {
            saved
        } else {
            let prompt = build_prompt(std_no, std_name, digest, batch);
            match llm::structured_call(s, None, &prompt, &batch_schema()) {
                Ok(res) => {
                    let links = res
                        .get("links")
                        .and_then(|a| a.as_array())
                        .cloned()
                        .unwrap_or_default();
                    save_batch_result(idx, &json!(links));
                    // 逐批实时生长：注册本批新概念，若概念数变化则刷新 digest
                    if let Some(new_digest) = on_batch_links(idx, &links) {
                        *digest = new_digest;
                    }
                    links
                }
                Err(e) => {
                    let msg = format!("条款本体批次 {} 失败: {}", idx + 1, e);
                    eprintln!("[import] {}", msg);
                    blog::log(&format!("[import] {}", msg));
                    if first_err.is_none() {
                        first_err = Some(msg);
                    }
                    failed_count += 1;
                    Vec::new() // 跳过该批次，继续下一批
                }
            }
        };
        let elapsed = t0.elapsed().as_secs_f64();
        eprintln!(
            "[import] 条款本体批次 {}/{} 完成，耗时 {:.1}s",
            idx + 1,
            total,
            elapsed
        );
        results.extend(batch_links);
        on_batch(idx + 1, total, elapsed);
    }
    // 全部批次均失败 → 返回 Err（调用方可据此标记失败计数）
    if results.is_empty() && failed_count == total {
        return Err(first_err.unwrap_or_else(|| "全部批次失败".into()));
    }
    if failed_count > 0 {
        eprintln!(
            "[import] 条款本体标引: {}/{} 批次失败（已跳过，保留部分结果）",
            failed_count, total
        );
        blog::log(&format!(
            "[import] 条款本体标引: {}/{} 批次失败（已跳过，保留部分结果）",
            failed_count, total
        ));
    }
    Ok(results)
}

fn chunk<T: Clone>(vec: Vec<T>, size: usize) -> Vec<Vec<T>> {
    vec.chunks(size).map(|c| c.to_vec()).collect()
}

/// 归一化 LLM 返回的 clause_id：prompt 里条款以「[6.1] 6.1 …」展示，
/// 模型常把带方括号的编号抄回（"[6.1]"），与库内 clause_id（"6.1"）不匹配 →
/// 过滤时全部判为幻觉而丢弃。这里剥掉首尾方括号与空白，兼容两种写法。
fn normalize_clause_id(s: &str) -> String {
    s.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim()
        .to_string()
}

/// DB 写入（finalize 调用，须在文档级本体标引之后）：
/// 1) 新概念走 plan_ontology 自维护（建节点/插中间/防环）
/// 2) 属性名 → ontology_properties（缺失则建）
/// 3) 覆盖语义写 clause_ontology；返回写入边数
pub fn register_clause_ontology(
    conn: &mut rusqlite::Connection,
    standard_id: &str,
    links: &[Value],
    existing_concepts: &[Value],
    valid_clause_ids: &std::collections::HashSet<String>,
) -> Result<usize, String> {
    // 0) 过滤 LLM 幻觉 clause_id（防 FK 违约）；归一化去方括号（模型常抄回 "[6.1]"）
    let links: Vec<Value> = links
        .iter()
        .filter(|item| {
            item.get("clause_id")
                .and_then(|v| v.as_str())
                .map(|c| valid_clause_ids.contains(&normalize_clause_id(c)))
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    // 1) 收集新概念（名称不可解析的），带 LLM 建议父
    let known = |name: &str| scope::resolve_concept_id(existing_concepts, name).is_some();
    let mut new_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut new_concepts: Vec<Value> = Vec::new();
    for item in &links {
        for l in item
            .get("links")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let name = l
                .get("concept")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if name.is_empty() || known(name) || !new_seen.insert(name.to_string()) {
                continue;
            }
            let parent = l
                .get("parent")
                .and_then(|v| v.as_str())
                .filter(|p| !p.trim().is_empty());
            new_concepts.push(json!({ "name": name, "parentId": parent }));
        }
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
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
        eprintln!("[ontology] 条款级新概念入库: {} 个", to_upsert.len());
    }
    // 2) 属性表（名称 → id；缺失则建）
    let mut prop_ids: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    {
        let mut stmt = tx
            .prepare("SELECT id, name FROM ontology_properties")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows.filter_map(|r| r.ok()) {
            prop_ids.insert(row.1, row.0);
        }
    }
    // 3) 覆盖写入 clause_ontology
    tx.execute(
        "DELETE FROM clause_ontology WHERE standard_id = ?1",
        [standard_id],
    )
    .map_err(|e| e.to_string())?;
    let mut name_to_id: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for c in existing_concepts {
        if let (Some(id), Some(name)) = (
            c.get("id").and_then(|v| v.as_str()),
            c.get("name").and_then(|v| v.as_str()),
        ) {
            name_to_id.insert(name.to_string(), id.to_string());
        }
    }
    let mut written = 0usize;
    for item in links {
        // 归一化 clause_id（去方括号），确保写入库内真实编号
        let clause_id =
            normalize_clause_id(item.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""));
        if clause_id.is_empty() {
            continue;
        }
        for l in item
            .get("links")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let name = l
                .get("concept")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if name.is_empty() {
                continue;
            }
            let concept_id = match name_to_id.get(name) {
                Some(id) => id.clone(),
                // 别名命中或新概念：解析失败则 id 派生自名称
                None => scope::resolve_concept_id(existing_concepts, name)
                    .unwrap_or_else(|| scope::concept_id(name)),
            };
            let relation = l
                .get("relation")
                .and_then(|v| v.as_str())
                .filter(|r| *r == "constrains" || *r == "applies_to")
                .unwrap_or("applies_to");
            let (property_id, property_value) = match l.get("property").and_then(|v| v.as_str()) {
                Some(pname) if !pname.trim().is_empty() => {
                    let pid = match prop_ids.get(pname) {
                        Some(id) => id.clone(),
                        None => {
                            let pid = scope::property_id(pname);
                            tx.execute(
                                "INSERT OR IGNORE INTO ontology_properties (id, name) VALUES (?1, ?2)",
                                rusqlite::params![pid, pname],
                            )
                            .map_err(|e| e.to_string())?;
                            prop_ids.insert(pname.to_string(), pid.clone());
                            pid
                        }
                    };
                    (
                        pid,
                        l.get("value").and_then(|v| v.as_str()).map(String::from),
                    )
                }
                _ => (String::new(), None),
            };
            tx.execute(
                "INSERT OR IGNORE INTO clause_ontology (standard_id, clause_id, concept_id, property_id, property_value, relation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![standard_id, clause_id, concept_id, property_id, property_value, relation],
            )
            .map_err(|e| e.to_string())?;
            written += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(written)
}

/// 条款本体补跑/重跑。`force=true`（用户显式「重新标引」）时无视既有标引与连续失败上限
/// 重新抽取；覆盖写在 register_clause_ontology 的事务里，抽取失败旧边完整保留（WP-11 C3）。
pub fn backfill_clause_onto_inner(
    state: &crate::db::DbState,
    standard_id: &str,
    force: bool,
) -> Result<usize, String> {
    // 1) 标准行（standard_no / standard_name / scope_metadata）
    let (std_no, std_name, scope_meta): (String, String, Option<String>) = {
        let conn = state.lock();
        conn.query_row(
            "SELECT standard_no, standard_name, scope_metadata FROM standards WHERE standard_id=?1",
            [standard_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| format!("标准不存在: {}", e))?
    };
    // 2) 条款（test_requirement 文本 → JSON 对象，与导入流水线 prompt 输入同构）
    let clauses: Vec<Value> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare(
                "SELECT clause_id, title, content, test_requirement, is_testable_item
                 FROM clauses WHERE standard_id=?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([standard_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (cid, title, content, tr, testable) = row.map_err(|e| e.to_string())?;
            let test_requirement = tr
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .filter(|v| v.is_object());
            out.push(json!({
                "clause_id": cid,
                "title": title,
                "content": content,
                "test_requirement": test_requirement,
                "is_testable_item": testable != 0,
            }));
        }
        out
    };
    let testable: Vec<Value> = clauses
        .iter()
        .filter(|c| {
            c.get("is_testable_item")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    if testable.is_empty() {
        // 无可测条款 → 终检写 empty（0 边是真实状态，不是失败）
        {
            let mut conn = state.lock();
            finalize_clause_onto_status(&mut conn, standard_id);
        }
        return Ok(0);
    }
    // 3) 幂等：已有标引边则跳过 —— 判据与状态写同一个终检，不再各自数一遍
    if !force {
        let mut conn = state.lock();
        if finalize_clause_onto_status(&mut conn, standard_id) == "done" {
            return Ok(0);
        }
    }
    // 3b) 失败计数：连续失败 ≥3 次则跳过（防止 LLM 持续不可用时无限重试）；
    //     人工重跑（force）不设上限 —— 上限的意义正是「没有人在等它」。
    if !force {
        let conn = state.lock();
        let fail_count: i64 = conn
            .query_row(
                "SELECT COALESCE(clause_onto_fail_count, 0) FROM standards WHERE standard_id=?1",
                [standard_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if fail_count >= 3 {
            blog::log(&format!(
                "[backfill] 条款本体标引跳过: {}（连续失败 {} 次，需人工介入或 LLM 恢复后重置）",
                standard_id, fail_count
            ));
            return Ok(0);
        }
    }
    // 4) LLM 设置 + 概念清单 + digest（与 jobs.rs ④b 同构）
    let s = {
        let conn = state.lock();
        llm::load_settings(&conn)?
    };
    let load_concepts = |state: &crate::db::DbState| -> Vec<Value> {
        let conn = state.lock();
        let mut stmt = conn
            .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
            .ok();
        stmt.as_mut()
            .and_then(|st| {
                st.query_map([], |row| {
                    Ok(json!({
                        "id": row.get::<_, String>(0)?,
                        "name": row.get::<_, String>(1)?,
                        "aliases": row.get::<_, Option<String>>(2)?,
                        "parent_id": row.get::<_, Option<String>>(3)?,
                    }))
                })
                .ok()
            })
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    };
    let existing_concepts = load_concepts(state);
    let doc_concepts: Vec<Value> = scope_meta
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("concepts").and_then(|x| x.as_array()).cloned())
        .unwrap_or_default();
    // 锁纪律：digest 构建内部有 embedding HTTP（大本体），必须锁外（短锁版）
    let query = format!("{} {}", std_name, scope::extract_scope_text(&clauses));
    let mut digest =
        build_clause_digest_state(&s, state, &existing_concepts, &doc_concepts, &query);
    // 5) 批处理主循环（内存 checkpoint：补跑无 import_jobs 行可挂）
    let memo: std::sync::Mutex<std::collections::HashMap<usize, Vec<Value>>> =
        std::sync::Mutex::new(std::collections::HashMap::new());
    let links = match run_clause_onto(
        &s,
        &std_no,
        &std_name,
        &mut digest,
        &testable,
        |idx| memo.lock().unwrap().get(&idx).cloned(),
        |idx, v| {
            let arr = v.as_array().cloned().unwrap_or_default();
            memo.lock().unwrap().insert(idx, arr);
        },
        || false,
        |done, total, elapsed| {
            eprintln!(
                "[backfill] 条款本体标引 {}/{}（{:.0}s）",
                done, total, elapsed
            )
        },
        |idx, batch_links| {
            // 逐批实时生长：注册本批新概念 → 若概念数变化则重建 digest
            let (new_count, _changed_ids) = {
                let mut conn = state.lock();
                let concepts = load_concepts(state);
                register_batch_concepts(&mut conn, &concepts, batch_links)
                    .unwrap_or((0, Vec::new()))
            };
            if new_count > 0 {
                let concepts = load_concepts(state);
                eprintln!(
                    "[backfill] 逐批生长: 批 {} 新增 {} 概念，刷新 digest（共 {} 概念）",
                    idx + 1,
                    new_count,
                    concepts.len()
                );
                Some(build_clause_digest_state(
                    &s,
                    state,
                    &concepts,
                    &doc_concepts,
                    &query,
                ))
            } else {
                None
            }
        },
    ) {
        Ok(l) => l,
        Err(e) => {
            // 全部批次失败：递增失败计数，返回 0（不传播错误，避免前端无限重试）
            blog::log(&format!(
                "[backfill] 条款本体标引失败（{}）: {}",
                standard_id, e
            ));
            {
                let mut conn = state.lock();
                let _ = conn.execute(
                    "UPDATE standards SET clause_onto_fail_count = COALESCE(clause_onto_fail_count, 0) + 1 WHERE standard_id=?1",
                    [standard_id],
                );
                // WP-11 C2：旧写法只加计数、不写状态 → 级联清空后残留的 done 永远不会变 failed，
                // 详情徽标与对齐前体检都看不见失败。终检按库内实况写（仍有边则维持 done）。
                finalize_clause_onto_status(&mut conn, standard_id);
            }
            return Ok(0);
        }
    };
    // 6) 落库（重新加载概念清单：scope 补全可能刚写入新概念）
    let existing_now = load_concepts(state);
    let valid_ids: std::collections::HashSet<String> = clauses
        .iter()
        .filter_map(|c| {
            c.get("clause_id")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .collect();
    let written = {
        let mut conn = state.lock();
        register_clause_ontology(&mut conn, standard_id, &links, &existing_now, &valid_ids)
    }?;
    // 7) 成功：重置失败计数 + 终检写状态（有可测条款却 0 边 → failed，不再记 empty）
    {
        let mut conn = state.lock();
        let _ = conn.execute(
            "UPDATE standards SET clause_onto_fail_count = 0 WHERE standard_id=?1",
            [standard_id],
        );
        finalize_clause_onto_status(&mut conn, standard_id);
    }
    blog::log(&format!(
        "[backfill] 条款本体标引完成: {}（{} 条边）",
        standard_id, written
    ));
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dummy_settings() -> llm::LlmSettings {
        llm::LlmSettings {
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
        }
    }

    #[test]
    fn test_build_digest_small_ontology_full() {
        // 小本体（≤150）直接全量 digest，不走检索
        let existing = vec![json!({"id":"c-a","name":"变压器","aliases":null,"parent_id":null})];
        let doc = vec![json!({"name":"油浸式变压器","parent":"变压器"})];
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let s = dummy_settings();
        let digest = build_clause_digest(&s, &conn, &existing, &doc, "变压器试验");
        assert!(digest.contains("油浸式变压器（父：变压器）"));
        assert!(digest.contains("变压器"));
    }

    #[test]
    fn test_build_digest_dedup_doc_concepts() {
        let existing = vec![json!({"id":"c-a","name":"变压器","aliases":null,"parent_id":null})];
        // 文档概念与已有重名 → 不重复列出
        let doc = vec![json!({"name":"变压器","parent":null})];
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let s = dummy_settings();
        let digest = build_clause_digest(&s, &conn, &existing, &doc, "x");
        assert!(!digest.contains("本文档概念"));
    }

    #[test]
    fn test_normalize_clause_id() {
        assert_eq!(normalize_clause_id("6.1"), "6.1");
        assert_eq!(normalize_clause_id("[6.1]"), "6.1");
        assert_eq!(normalize_clause_id(" [6.1] "), "6.1");
        assert_eq!(normalize_clause_id("[ A-10 ]"), "A-10");
        assert_eq!(normalize_clause_id(""), "");
        // 仅单侧括号也剥掉
        assert_eq!(normalize_clause_id("[6.1"), "6.1");
        assert_eq!(normalize_clause_id("6.1]"), "6.1");
    }

    #[test]
    fn test_register_accepts_bracketed_clause_id() {
        // 模型常把 prompt 里「[6.1]」的方括号抄回 clause_id；归一化后应匹配库内编号并写入
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ontology_concepts (id TEXT PRIMARY KEY, name TEXT, aliases TEXT, parent_id TEXT, kind TEXT, source TEXT);
             CREATE TABLE ontology_properties (id TEXT PRIMARY KEY, name TEXT);
             CREATE TABLE clause_ontology (standard_id TEXT, clause_id TEXT, concept_id TEXT, property_id TEXT, property_value TEXT, relation TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-1', '油浸式变压器')",
            [],
        )
        .unwrap();
        let existing =
            vec![json!({"id":"c-1","name":"油浸式变压器","aliases":null,"parent_id":null})];
        let valid_ids: std::collections::HashSet<String> =
            vec!["6.1".to_string()].into_iter().collect();
        // LLM 返回带方括号的 clause_id（"[6.1]"）
        let links = vec![json!({
            "clause_id": "[6.1]",
            "links": [{"concept":"油浸式变压器","relation":"applies_to","property":null,"value":null,"parent":null}]
        })];
        let written =
            register_clause_ontology(&mut conn, "STD-X", &links, &existing, &valid_ids).unwrap();
        assert_eq!(written, 1);
        let cid: String = conn
            .query_row("SELECT clause_id FROM clause_ontology", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cid, "6.1");
    }

    #[test]
    fn test_register_rejects_hallucinated_clause_id() {
        // 不存在的 clause_id（幻觉）仍应被过滤，不写入
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ontology_concepts (id TEXT PRIMARY KEY, name TEXT, aliases TEXT, parent_id TEXT, kind TEXT, source TEXT);
             CREATE TABLE ontology_properties (id TEXT PRIMARY KEY, name TEXT);
             CREATE TABLE clause_ontology (standard_id TEXT, clause_id TEXT, concept_id TEXT, property_id TEXT, property_value TEXT, relation TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-1', '油浸式变压器')",
            [],
        )
        .unwrap();
        let existing =
            vec![json!({"id":"c-1","name":"油浸式变压器","aliases":null,"parent_id":null})];
        let valid_ids: std::collections::HashSet<String> =
            vec!["6.1".to_string()].into_iter().collect();
        // 幻觉 clause_id "9.9"（不在 valid_ids）
        let links = vec![json!({
            "clause_id": "[9.9]",
            "links": [{"concept":"油浸式变压器","relation":"applies_to","property":null,"value":null,"parent":null}]
        })];
        let written =
            register_clause_ontology(&mut conn, "STD-X", &links, &existing, &valid_ids).unwrap();
        assert_eq!(written, 0);
    }

    #[test]
    fn test_prompt_contains_clauses_and_rules() {
        let batch = vec![json!({
            "clause_id": "7.1",
            "title": "试验要求",
            "content": "应按 4.2.1 的规定进行试验",
            "test_requirement": {"item_name": "绝缘电阻"}
        })];
        let p = build_prompt("GB/T 1", "测试标准", "概念清单内容", &batch);
        assert!(p.contains("[7.1] 试验要求（检测项：绝缘电阻）"));
        assert!(p.contains("概念清单内容"));
        assert!(p.contains("constrains"));
    }

    // ---- WP-11 C2：条款本体标引终检（与报告侧 A/B 段终检对称）----

    /// 完整 schema + 一份标准 + 一条可测条款 + 一个概念（不含标引边）
    fn migrated_conn(testable: i64) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB 1','标准1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title, is_testable_item) VALUES ('6.1','s1','绝缘电阻',?1)",
            [testable],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-1','油浸式变压器')",
            [],
        )
        .unwrap();
        conn
    }

    fn stored_status(conn: &rusqlite::Connection) -> Option<String> {
        conn.query_row(
            "SELECT clause_onto_status FROM standards WHERE standard_id='s1'",
            [],
            |r| r.get::<_, Option<String>>(0),
        )
        .unwrap()
    }

    #[test]
    fn finalize_marks_failed_when_testable_clauses_have_no_edges() {
        // C2 现场：重新导入级联清空 clause_ontology，旧状态仍是 done → 终检必须拉回 failed
        let mut conn = migrated_conn(1);
        set_clause_onto_status(&mut conn, "s1", "done");
        assert_eq!(finalize_clause_onto_status(&mut conn, "s1"), "failed");
        assert_eq!(stored_status(&conn).as_deref(), Some("failed"));
    }

    #[test]
    fn finalize_marks_done_when_edges_exist() {
        let mut conn = migrated_conn(1);
        conn.execute(
            "INSERT INTO clause_ontology (standard_id, clause_id, concept_id) VALUES ('s1','6.1','c-1')",
            [],
        )
        .unwrap();
        assert_eq!(finalize_clause_onto_status(&mut conn, "s1"), "done");
        assert_eq!(stored_status(&conn).as_deref(), Some("done"));
    }

    #[test]
    fn finalize_marks_empty_when_no_testable_clause() {
        // 无可测条款 → 0 边是真实状态，不能报 failed（否则重跑无限循环）
        let mut conn = migrated_conn(0);
        set_clause_onto_status(&mut conn, "s1", "processing");
        assert_eq!(finalize_clause_onto_status(&mut conn, "s1"), "empty");
        assert_eq!(stored_status(&conn).as_deref(), Some("empty"));
    }

    #[test]
    fn cascade_wipe_leaves_zero_edges_so_finalize_is_the_only_guard() {
        // 归一化 C2 的成因：删 clauses 会级联清空 clause_ontology，而状态列不受影响
        let mut conn = migrated_conn(1);
        conn.execute(
            "INSERT INTO clause_ontology (standard_id, clause_id, concept_id) VALUES ('s1','6.1','c-1')",
            [],
        )
        .unwrap();
        set_clause_onto_status(&mut conn, "s1", "done");
        conn.execute("DELETE FROM clauses WHERE standard_id='s1'", [])
            .unwrap();
        let edges: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM clause_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(edges, 0, "FK 级联应已清空标引边");
        assert_eq!(
            stored_status(&conn).as_deref(),
            Some("done"),
            "状态列不会自己变（所以必须显式终检）"
        );
        // 重导入在同一事务内重建条款 → 终检按「有可测条款 + 0 边」判 failed
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title, is_testable_item) VALUES ('6.1','s1','绝缘电阻',1)",
            [],
        )
        .unwrap();
        assert_eq!(finalize_clause_onto_status(&mut conn, "s1"), "failed");
    }

    #[test]
    fn clause_onto_status_is_written_only_by_finalize() {
        // WP-11：状态判定点只能有一个 —— 除本文件的定义与 finalize 内部，
        // 任何调用点都不得直接写 set_clause_onto_status（否则「done 但 0 边」可再生长）
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        fn scan(dir: &std::path::Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    scan(&p, out);
                    continue;
                }
                if p.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                if p.file_name().and_then(|e| e.to_str()) == Some("clause_onto.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap();
                if text.contains("set_clause_onto_status(") {
                    out.push(p.file_name().unwrap().to_string_lossy().to_string());
                }
            }
        }
        scan(&root, &mut offenders);
        assert!(
            offenders.is_empty(),
            "直接写 clause_onto_status 的调用点：{:?} —— 请改走 finalize_clause_onto_status",
            offenders
        );
    }
}
