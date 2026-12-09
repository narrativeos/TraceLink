use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct StandardDTO {
    pub standard_id: String,
    pub standard_no: String,
    pub standard_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    /// 原始范围备注（来自 TraceView 人工/解析），仅供 UI 展示/参考，**不用于适用性判定**
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_note: Option<String>,
    /// 结构化适用范围（Phase 1 LLM 从「范围/总则」章抽取），**标准级适用性判定的唯一依据**
    /// （checkStandardApplicability / autoMatchStandards）；NULL 表示尚未抽取（旧标准待回填）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_metadata: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
    /// PDF 绝对路径（导入时持久化，预览优先使用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ClauseDTO {
    pub clause_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_page: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement_type: Option<String>,
    #[serde(default)]
    pub is_testable_item: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger_condition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_requirement: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applies_to: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotation_status: Option<String>,
}

/// 重新标引标准本体（可重跑的一等步骤）：worker 线程异步执行本体阶段
/// （scope → chapter → clause），逐标准推送 standard://ontology-progress 进度事件。
/// 读取标准（含 clauses）；P5-C1 供 alignment 模块直接复用（避免 command 往返）
pub fn get_standard_impl(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<Option<serde_json::Value>, String> {
    let std_row: Option<String> = conn
        .query_row(
            "SELECT json_object('standard_id', standard_id, 'standard_no', standard_no, 'standard_name', standard_name, 'nature', nature, 'version_status', version_status, 'supersedes', supersedes, 'scope_note', scope_note, 'scope_metadata', scope_metadata, 'source_file', source_file, 'pdf_path', pdf_path, 'standard_onto_status', standard_onto_status, 'created_at', created_at, 'updated_at', updated_at) FROM standards WHERE standard_id = ?1",
            rusqlite::params![standard_id],
            |row| row.get(0),
        )
        .ok();

    let mut result: serde_json::Value = match std_row {
        Some(s) => serde_json::from_str::<serde_json::Value>(&s).map_err(|e| e.to_string())?,
        None => return Ok(None),
    };
    // scope_metadata 在 json_object 中是字符串（TEXT 列存的 JSON 串），解析回对象（与 clauses.applies_to 同模式）
    if let Some(s) = result.get("scope_metadata").and_then(|v| v.as_str()) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
            result["scope_metadata"] = v;
        }
    }

    let mut stmt = conn
        .prepare("SELECT clause_id, title, level, parent_id, chapter_id, chapter_title, section_id, section_title, source_page, content, requirement_type, is_testable_item, trigger_condition, test_requirement, keywords, applies_to, annotation_status, clause_role FROM clauses WHERE standard_id = ?1 ORDER BY clause_id")
        .map_err(|e| e.to_string())?;
    let clauses: Vec<serde_json::Value> = stmt
        .query_map(rusqlite::params![standard_id], |row| {
            Ok(serde_json::json!({
                "clause_id": row.get::<_, String>(0)?,
                "title": row.get::<_, String>(1)?,
                "level": row.get::<_, Option<i32>>(2)?,
                "parent_id": row.get::<_, Option<String>>(3)?,
                "chapter_id": row.get::<_, Option<String>>(4)?,
                "chapter_title": row.get::<_, Option<String>>(5)?,
                "section_id": row.get::<_, Option<String>>(6)?,
                "section_title": row.get::<_, Option<String>>(7)?,
                "source_page": row.get::<_, Option<i32>>(8)?,
                "content": row.get::<_, Option<String>>(9)?,
                "requirement_type": row.get::<_, Option<String>>(10)?,
                "is_testable_item": row.get::<_, i32>(11)? != 0,
                "trigger_condition": row.get::<_, Option<String>>(12)?,
                "test_requirement": row.get::<_, Option<String>>(13)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
                "keywords": row.get::<_, Option<String>>(14)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
                "applies_to": row.get::<_, Option<String>>(15)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
                "annotation_status": row.get::<_, Option<String>>(16)?,
                "clause_role": row.get::<_, Option<String>>(17)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    result["clauses"] = serde_json::json!(clauses);
    Ok(Some(result))
}

/// 删除标准核心逻辑（conn 版，供测试复用）：
/// 除实体本身外，级联清理无 FK 约束的派生数据（clause 向量 / scope_diff_log /
/// review_provenance），审计留痕。
pub fn delete_standard_impl(
    conn: &mut rusqlite::Connection,
    standard_id: &str,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;

    // WP-38：删标准同样级联清掉引用它的结论，计数必须在删之前取
    let count = |sql: &str| -> Result<i64, String> {
        tx.query_row(sql, rusqlite::params![standard_id], |r| r.get(0))
            .map_err(|e| e.to_string())
    };
    let session_refs = count("SELECT COUNT(*) FROM session_standards WHERE standard_id = ?1")?;
    let mappings = count("SELECT COUNT(*) FROM mappings WHERE standard_id = ?1")?;

    // v49+ session_standards.standard_id 已有 ON DELETE CASCADE，删标准会自动清理会话引用；
    // 此处手动删除保留为冗余保险（显式、无害）
    tx.execute(
        "DELETE FROM session_standards WHERE standard_id = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;

    // mappings / unmatched 无 FK 约束，清理避免孤儿数据
    tx.execute(
        "DELETE FROM mappings WHERE standard_id = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM unmatched WHERE standard_id = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;

    // 无 FK 约束的派生数据，同样清理避免孤儿：
    // - clause 向量：ref_id 格式 "standard_id#clause_id"，按 standard_id 前缀删除
    //   （与 report_pipeline 重导入时清 report_item 向量的前缀模式一致）
    // - scope_diff_log：按 standard_id 清理（会话侧由 delete_report 清理）
    // - review_provenance：按 standard_id 清理（会话侧由 delete_report 清理）
    tx.execute(
        "DELETE FROM embeddings WHERE collection='clause'
         AND substr(ref_id, 1, instr(ref_id, '#') - 1) = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM scope_diff_log WHERE standard_id = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM review_provenance WHERE standard_id = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;

    // 删除标准（clauses / domain_suggestions / standard_domains / standard_ontology 有 CASCADE 自动清理）
    tx.execute(
        "DELETE FROM standards WHERE standard_id = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;

    crate::db::audit::record_entity(
        &tx,
        "standards",
        standard_id,
        "standard_delete",
        serde_json::json!({ "session_refs": session_refs, "mappings": mappings }),
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================================
// 预存检验方案模板（v20）
// ============================================================================

fn map_check_template_row(r: &rusqlite::Row) -> rusqlite::Result<serde_json::Value> {
    Ok(serde_json::json!({
        "clause_id": r.get::<_, String>(0)?,
        "check_index": r.get::<_, i32>(1)?,
        "check_type": r.get::<_, String>(2)?,
        "limit_text": r.get::<_, String>(3)?,
        "spec_template": r.get::<_, Option<String>>(4)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
        "executor_hint": r.get::<_, String>(5)?,
        "source": r.get::<_, String>(6)?,
        "jdm": r.get::<_, Option<String>>(7)?,
    }))
}

/// 读取预存检验方案模板（conn 级内部实现，供 Tauri 命令与 Rust 流水线共用）
pub fn get_check_templates_conn(
    conn: &rusqlite::Connection,
    standard_id: &str,
    clause_id: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let sql = if clause_id.is_empty() {
        "SELECT clause_id, check_index, check_type, limit_text, spec_template, executor_hint, source, jdm FROM clause_check_templates WHERE standard_id = ?1 ORDER BY clause_id, check_index"
    } else {
        "SELECT clause_id, check_index, check_type, limit_text, spec_template, executor_hint, source, jdm FROM clause_check_templates WHERE standard_id = ?1 AND clause_id = ?2 ORDER BY check_index"
    };
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let rows = if clause_id.is_empty() {
        stmt.query_map(rusqlite::params![standard_id], map_check_template_row)
            .map_err(|e| e.to_string())?
    } else {
        stmt.query_map(
            rusqlite::params![standard_id, clause_id],
            map_check_template_row,
        )
        .map_err(|e| e.to_string())?
    };
    let mut out = vec![];
    for r in rows.filter_map(|r| r.ok()) {
        // 惰性回填：有 spec 无 jdm → 现场编译并持久化
        let has_jdm = r
            .get("jdm")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        if !has_jdm {
            if let Some(spec) = r.get("spec_template").cloned().filter(|v| !v.is_null()) {
                if let Ok(jdm) = crate::rules::evaluate::compile_jdm(&spec) {
                    let cid = r
                        .get("clause_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let idx = r.get("check_index").and_then(|v| v.as_i64()).unwrap_or(0);
                    let _ = conn.execute(
                        "UPDATE clause_check_templates SET jdm = ?1 WHERE standard_id = ?2 AND clause_id = ?3 AND check_index = ?4",
                        rusqlite::params![jdm, standard_id, cid, idx],
                    );
                    let mut r2 = r.clone();
                    if let Some(obj) = r2.as_object_mut() {
                        obj.insert("jdm".into(), serde_json::Value::String(jdm));
                    }
                    out.push(r2);
                    continue;
                }
            }
        }
        out.push(r);
    }
    Ok(out)
}

/// 读取预存检验方案模板：clause_id 为空时返回该标准全部条款的模板
/// v33: 存量模板 jdm 为空且 spec 可编译时惰性回填（编译失败静默保留旧路径）
/// 批量保存检验方案模板（覆盖式：先删后插；conn 级内部实现）
pub fn save_check_templates_conn(
    conn: &rusqlite::Connection,
    standard_id: &str,
    clause_id: &str,
    templates: &[serde_json::Value],
    source: &str,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM clause_check_templates WHERE standard_id = ?1 AND clause_id = ?2",
        rusqlite::params![standard_id, clause_id],
    )
    .map_err(|e| e.to_string())?;
    for (i, tpl) in templates.iter().enumerate() {
        let spec = tpl
            .get("spec_template")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        // v33: 模板携带 JDM（JS 侧编译）；缺失且有 spec 时 Rust 侧兜底编译
        let jdm = tpl
            .get("jdm")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                if spec.is_null() {
                    None
                } else {
                    crate::rules::evaluate::compile_jdm(&spec).ok()
                }
            });
        conn.execute(
            "INSERT INTO clause_check_templates (standard_id, clause_id, check_index, check_type, limit_text, spec_template, executor_hint, source, jdm)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                standard_id,
                clause_id,
                i as i32,
                tpl.get("check_type").and_then(|v| v.as_str()).unwrap_or("限值比对"),
                tpl.get("limit_text").and_then(|v| v.as_str()).unwrap_or(""),
                if spec.is_null() { None } else { Some(spec.to_string()) },
                tpl.get("executor_hint").and_then(|v| v.as_str()).unwrap_or("auto"),
                source,
                jdm,
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 批量保存检验方案模板（覆盖式：先删后插）
/// 批量生成并保存某标准所有可检条款的检验方案模板（导入时调用）
/// 内部实现（接受 &Connection，供导入流水线直接调用）
pub fn generate_check_templates_inner(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<usize, String> {
    let mut stmt = conn
        .prepare("SELECT clause_id, test_requirement FROM clauses WHERE standard_id = ?1 AND is_testable_item = 1")
        .map_err(|e| e.to_string())?;
    let clauses: Vec<(String, Option<String>)> = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let mut total = 0;
    for (clause_id, test_req_json) in &clauses {
        let tr: Option<serde_json::Value> = test_req_json
            .as_ref()
            .and_then(|s| serde_json::from_str(s).ok());
        let Some(tr) = tr else { continue };
        let limits = tr
            .get("limits")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let method_ref = tr
            .get("test_method_ref")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if limits.is_empty() && method_ref.is_none() {
            continue;
        }
        let mut templates: Vec<serde_json::Value> = Vec::new();
        for l in &limits {
            let accept = l
                .get("accept_criteria")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let max_pct = l.get("max_pct").and_then(|v| v.as_f64());
            let ltype = l
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("threshold");
            let mut spec = serde_json::json!({
                "op": null, "value": null, "unit": null, "min": null, "max": null,
                "scope": "single", "group_by": null, "derive": null, "filter": null, "expect": null
            });
            if let Some(pct) = max_pct {
                spec["op"] = serde_json::json!("<=");
                spec["value"] = serde_json::json!(pct);
                spec["unit"] = serde_json::json!("%");
            } else if ltype == "threshold" {
                if let Some(cap) = accept.find(['≥', '≤', '>', '<']) {
                    let after = &accept[cap..];
                    let num_str: String = after
                        .chars()
                        .take_while(|c| c.is_ascii_digit() || *c == '.')
                        .collect();
                    if !num_str.is_empty() {
                        let val: f64 = num_str.parse().unwrap_or(0.0);
                        let op = if after.starts_with('≥') || after.starts_with('>') {
                            ">="
                        } else {
                            "<="
                        };
                        spec["op"] = serde_json::json!(op);
                        spec["value"] = serde_json::json!(val);
                    }
                }
                if let Some(m) = accept.find('~') {
                    let before: String = accept[..m]
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_digit() || *c == '.')
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    let after: String = accept[m + 1..]
                        .chars()
                        .take_while(|c| c.is_ascii_digit() || *c == '.')
                        .collect();
                    if !before.is_empty() && !after.is_empty() {
                        spec["op"] = serde_json::json!("range");
                        spec["min"] = serde_json::json!(before.parse::<f64>().unwrap_or(0.0));
                        spec["max"] = serde_json::json!(after.parse::<f64>().unwrap_or(0.0));
                    }
                }
            }
            // v33: 编译 JDM 决策表（Zen 规则引擎）；编译失败不阻塞（运行时走旧路径/现场编译）
            let jdm = crate::rules::evaluate::compile_jdm(&spec).ok();
            templates.push(serde_json::json!({
                "check_type": "限值比对",
                "limit_text": accept,
                "spec_template": spec,
                "jdm": jdm,
                "executor_hint": if spec["op"].is_null() { "llm" } else { "auto" }
            }));
        }
        if let Some(ref m) = method_ref {
            templates.push(serde_json::json!({
                "check_type": "方法检查",
                "limit_text": m,
                "spec_template": null,
                "executor_hint": "llm"
            }));
        }
        if templates.is_empty() {
            continue;
        }
        conn.execute(
            "DELETE FROM clause_check_templates WHERE standard_id = ?1 AND clause_id = ?2",
            rusqlite::params![standard_id, clause_id],
        )
        .map_err(|e| e.to_string())?;
        for (i, tpl) in templates.iter().enumerate() {
            let spec = tpl
                .get("spec_template")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let jdm = tpl
                .get("jdm")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string());
            conn.execute(
                "INSERT INTO clause_check_templates (standard_id, clause_id, check_index, check_type, limit_text, spec_template, executor_hint, source, jdm)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'import', ?8)",
                rusqlite::params![
                    standard_id, clause_id, i as i32,
                    tpl.get("check_type").and_then(|v| v.as_str()).unwrap_or("限值比对"),
                    tpl.get("limit_text").and_then(|v| v.as_str()).unwrap_or(""),
                    if spec.is_null() { None } else { Some(spec.to_string()) },
                    tpl.get("executor_hint").and_then(|v| v.as_str()).unwrap_or("auto"),
                    jdm,
                ],
            ).map_err(|e| e.to_string())?;
        }
        total += 1;
    }
    if total > 0 {
        eprintln!("[TraceLink] 检验方案模板生成: {} 个条款", total);
    }
    Ok(total)
}

// ============================================================================
// 检验方案实体（v21）
// ============================================================================

/// 保存检验方案（插入或更新）
/// 批量保存检验方案
/// 读取某会话的所有检验方案
/// 更新检验方案状态/结果
/// 删除某会话的所有检验方案（会话重置时）
/// WP-11 C2 · 对齐前的本体完整性体检：所选标准里有可测条款却 0 条标引边的，列出来。
/// 为什么不能只看 `clause_onto_status`：状态列写在 standards 行上，重新导入时
/// `DELETE FROM clauses` 的 FK 级联清空 `clause_ontology` 不会回头改它（终检负责改，
/// 但历史库里的标准可能仍是旧的 done）—— 所以体检按实况查，不按自述查。
/// 返回 `[]` 表示可安全对齐；非空 → 前端提示「本体路召回会静默为 0」，不阻断（对齐仍可靠词面路）。
pub fn ontology_incomplete_standards_impl(
    conn: &rusqlite::Connection,
    standard_ids: &[String],
) -> Result<Vec<serde_json::Value>, String> {
    if standard_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for sid in standard_ids {
        let row: Option<(String, String, Option<String>, i64, i64)> = conn
            .query_row(
                "SELECT s.standard_no, s.standard_name, s.clause_onto_status,
                        (SELECT COUNT(*) FROM clauses c WHERE c.standard_id = s.standard_id AND c.is_testable_item = 1),
                        (SELECT COUNT(*) FROM clause_ontology o WHERE o.standard_id = s.standard_id)
                 FROM standards s WHERE s.standard_id = ?1",
                [sid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .ok();
        let Some((no, name, status, testable, edges)) = row else {
            continue;
        };
        if testable > 0 && edges == 0 {
            out.push(serde_json::json!({
                "standard_id": sid,
                "standard_no": no,
                "standard_name": name,
                "clause_onto_status": status,
                "testable_clauses": testable,
                "ontology_edges": edges,
            }));
        }
    }
    Ok(out)
}

/// 命令层包装（前端在发起对齐前调用）
pub fn list_standards_impl(conn: &rusqlite::Connection) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = conn
        .prepare("SELECT standard_id, standard_no, standard_name, nature, version_status, created_at, trace_standard_snapshot FROM standards ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(serde_json::json!({
                "standard_id": row.get::<_, String>(0)?,
                "standard_no": row.get::<_, String>(1)?,
                "standard_name": row.get::<_, String>(2)?,
                "nature": row.get::<_, Option<String>>(3)?,
                "version_status": row.get::<_, Option<String>>(4)?,
                "created_at": row.get::<_, String>(5)?,
                "trace_standard_snapshot": row.get::<_, Option<String>>(6)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}
pub fn save_standard_impl(
    conn: &rusqlite::Connection,
    standard: &StandardDTO,
) -> Result<String, String> {
    // v30: 改为 ON CONFLICT upsert。原 INSERT OR REPLACE 是整行删除重插，
    // 会清空未列出的列（domain_id / created_at / clause_onto_fail_count / clause_onto_status）。
    conn.execute(
        "INSERT INTO standards (standard_id, standard_no, standard_name, nature, version_status, supersedes, scope_note, scope_metadata, source_file, pdf_path, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, datetime('now'))
         ON CONFLICT(standard_id) DO UPDATE SET
           standard_no = excluded.standard_no,
           standard_name = excluded.standard_name,
           nature = excluded.nature,
           version_status = excluded.version_status,
           supersedes = excluded.supersedes,
           scope_note = excluded.scope_note,
           scope_metadata = excluded.scope_metadata,
           source_file = excluded.source_file,
           pdf_path = excluded.pdf_path,
           updated_at = datetime('now')",
        rusqlite::params![
            standard.standard_id,
            standard.standard_no,
            standard.standard_name,
            standard.nature,
            standard.version_status,
            standard.supersedes,
            standard.scope_note,
            standard.scope_metadata.as_ref().and_then(|v| serde_json::to_string(v).ok()),
            standard.source_file,
            standard.pdf_path,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(standard.standard_id.clone())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn save_clauses_impl(
    db: &crate::db::DbState,
    standard_id: String,
    clauses: Vec<ClauseDTO>,
) -> Result<(), String> {
    let conn = db.lock();
    for c in &clauses {
        conn.execute(
            "INSERT OR REPLACE INTO clauses (clause_id, standard_id, title, level, parent_id, chapter_id, chapter_title, section_id, section_title, source_page, content, requirement_type, is_testable_item, trigger_condition, test_requirement, keywords, applies_to, annotation_status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            rusqlite::params![
                c.clause_id,
                standard_id,
                c.title,
                c.level,
                c.parent_id,
                c.chapter_id,
                c.chapter_title,
                c.section_id,
                c.section_title,
                c.source_page,
                c.content,
                c.requirement_type,
                c.is_testable_item as i32,
                c.trigger_condition,
                c.test_requirement.as_ref().and_then(|v| serde_json::to_string(v).ok()),
                c.keywords.as_ref().and_then(|v| serde_json::to_string(v).ok()),
                c.applies_to.as_ref().and_then(|v| serde_json::to_string(v).ok()),
                c.annotation_status.as_deref().unwrap_or("pending"),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn rerun_standard_ontology_impl(
    db: &crate::db::DbState,
    standard_id: String,
) -> Result<(), String> {
    // 校验标准存在
    {
        let conn = db.lock();
        conn.query_row(
            "SELECT 1 FROM standards WHERE standard_id=?1",
            rusqlite::params![standard_id],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|_| format!("标准不存在: {}", standard_id))?;
    }
    // worker 线程异步执行（LLM 调用耗时，不阻塞主线程）
    let app2 = db.clone();
    std::thread::Builder::new()
        .name("standard-onto-rerun".into())
        .spawn(move || {
            let state = app2;
            let emit = |_v: &serde_json::Value| {
                let _ = _v; // 事件由宿主 sink 注入
            };
            match crate::import::maintenance::run_standard_ontology_stage(
                &state,
                &standard_id,
                emit,
            ) {
                Ok(()) => {
                    crate::import::blog::log(&format!("[rerun] 标准 {} 本体标引完成", standard_id))
                }
                Err(e) => {
                    let conn = state.lock();
                    let _ = conn.execute(
                        "UPDATE standards SET standard_onto_status='failed' WHERE standard_id=?1",
                        rusqlite::params![standard_id],
                    );
                    eprintln!("[rerun] 标准 {} 本体标引失败: {}", standard_id, e);
                }
            }
        })
        .map_err(|e| format!("启动重跑线程失败: {}", e))?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn get_standard_pdf_path_impl(
    db: &crate::db::DbState,
    standard_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock();
    let (pdf_path, source_file): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT pdf_path, source_file FROM standards WHERE standard_id = ?1",
            rusqlite::params![standard_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((None, None));
    // 优先：直接持久化的 PDF 绝对路径
    if let Some(p) = pdf_path {
        if !p.is_empty() && std::path::Path::new(&p).is_file() {
            let file_name = std::path::Path::new(&p)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            return Ok(Some(serde_json::json!({
                "path": p,
                "fileName": file_name,
                "exists": true,
            })));
        }
    }
    // 回退：source_file → project.json 解析
    let Some(sf) = source_file else {
        return Ok(None);
    };
    let resolved = crate::import::traceview::resolve_pdf_path_from_source(&sf);
    if let Some(_v) = &resolved {}
    Ok(resolved)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn get_check_templates_impl(
    db: &crate::db::DbState,
    standard_id: String,
    clause_id: String,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    get_check_templates_conn(&conn, &standard_id, &clause_id)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn save_check_templates_impl(
    db: &crate::db::DbState,
    standard_id: String,
    clause_id: String,
    templates: Vec<serde_json::Value>,
    source: String,
) -> Result<(), String> {
    let conn = db.lock();
    save_check_templates_conn(&conn, &standard_id, &clause_id, &templates, &source)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn generate_check_templates_impl(
    db: &crate::db::DbState,
    standard_id: String,
) -> Result<usize, String> {
    let conn = db.lock();
    generate_check_templates_inner(&conn, &standard_id)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn save_verification_plan_impl(
    db: &crate::db::DbState,
    plan: serde_json::Value,
) -> Result<(), String> {
    let conn = db.lock();
    conn.execute(
        "INSERT OR REPLACE INTO verification_plans (plan_id, session_id, standard_id, clause_id, item_id, mapping_key, plan_type, checks, status, result, evidence, plan_source, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, datetime('now'))",
        rusqlite::params![
            plan.get("plan_id").and_then(|v| v.as_str()).unwrap_or(""),
            plan.get("session_id").and_then(|v| v.as_str()).unwrap_or(""),
            plan.get("standard_id").and_then(|v| v.as_str()).unwrap_or(""),
            plan.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
            plan.get("item_id").and_then(|v| v.as_str()).unwrap_or(""),
            plan.get("mapping_key").and_then(|v| v.as_str()).unwrap_or(""),
            plan.get("plan_type").and_then(|v| v.as_str()).unwrap_or("clause"),
            plan.get("checks").and_then(|v| v.as_str()).unwrap_or("[]"),
            plan.get("status").and_then(|v| v.as_str()).unwrap_or("pending"),
            plan.get("result").and_then(|v| v.as_str()),
            plan.get("evidence").and_then(|v| v.as_str()),
            plan.get("plan_source").and_then(|v| v.as_str()).unwrap_or("template"),
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn save_verification_plans_impl(
    db: &crate::db::DbState,
    plans: Vec<serde_json::Value>,
) -> Result<usize, String> {
    let conn = db.lock();
    for plan in &plans {
        conn.execute(
            "INSERT OR REPLACE INTO verification_plans (plan_id, session_id, standard_id, clause_id, item_id, mapping_key, plan_type, checks, status, result, evidence, plan_source, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, datetime('now'))",
            rusqlite::params![
                plan.get("plan_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("session_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("standard_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("item_id").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("mapping_key").and_then(|v| v.as_str()).unwrap_or(""),
                plan.get("plan_type").and_then(|v| v.as_str()).unwrap_or("clause"),
                plan.get("checks").and_then(|v| v.as_str()).unwrap_or("[]"),
                plan.get("status").and_then(|v| v.as_str()).unwrap_or("pending"),
                plan.get("result").and_then(|v| v.as_str()),
                plan.get("evidence").and_then(|v| v.as_str()),
                plan.get("plan_source").and_then(|v| v.as_str()).unwrap_or("template"),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(plans.len())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn get_verification_plans_impl(
    db: &crate::db::DbState,
    session_id: String,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    let mut stmt = conn
        .prepare("SELECT plan_id, session_id, standard_id, clause_id, item_id, mapping_key, plan_type, checks, status, result, evidence, plan_source FROM verification_plans WHERE session_id = ?1 ORDER BY created_at")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![session_id], |r| {
            Ok(serde_json::json!({
                "plan_id": r.get::<_, String>(0)?,
                "session_id": r.get::<_, String>(1)?,
                "standard_id": r.get::<_, String>(2)?,
                "clause_id": r.get::<_, String>(3)?,
                "item_id": r.get::<_, String>(4)?,
                "mapping_key": r.get::<_, String>(5)?,
                "plan_type": r.get::<_, String>(6)?,
                "checks": r.get::<_, String>(7)?,
                "status": r.get::<_, String>(8)?,
                "result": r.get::<_, Option<String>>(9)?,
                "evidence": r.get::<_, Option<String>>(10)?,
                "plan_source": r.get::<_, String>(11)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn update_verification_plan_impl(
    db: &crate::db::DbState,
    plan_id: String,
    status: Option<String>,
    result: Option<String>,
    evidence: Option<String>,
) -> Result<(), String> {
    let conn = db.lock();
    let mut sets: Vec<&str> = vec!["updated_at = datetime('now')"];
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(s) = &status {
        sets.push("status = ?");
        params.push(Box::new(s.clone()));
    }
    if let Some(r) = &result {
        sets.push("result = ?");
        params.push(Box::new(r.clone()));
    }
    if let Some(e) = &evidence {
        sets.push("evidence = ?");
        params.push(Box::new(e.clone()));
    }
    params.push(Box::new(plan_id));
    let sql = format!(
        "UPDATE verification_plans SET {} WHERE plan_id = ?",
        sets.join(", ")
    );
    let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
    conn.execute(&sql, param_refs.as_slice())
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn delete_verification_plans_impl(
    db: &crate::db::DbState,
    session_id: String,
) -> Result<(), String> {
    let conn = db.lock();
    conn.execute(
        "DELETE FROM verification_plans WHERE session_id = ?1",
        rusqlite::params![session_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/standards.rs → impl）----
pub fn check_ontology_integrity_impl(
    db: &crate::db::DbState,
    standard_ids: Vec<String>,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    ontology_incomplete_standards_impl(&conn, &standard_ids)
}

#[cfg(test)]
#[cfg(test)]
mod tests {
    use super::*;

    fn migrated() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn
    }

    fn add_standard(conn: &rusqlite::Connection, id: &str, testable: i64, edges: i64) {
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES (?1, ?2, ?3)",
            rusqlite::params![id, format!("GB {}", id), id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title, is_testable_item) VALUES (?1, ?2, '条款', ?3)",
            rusqlite::params![format!("{}.1", id), id, testable],
        )
        .unwrap();
        if edges > 0 {
            conn.execute(
                "INSERT INTO ontology_concepts (id, name) VALUES (?1, ?1)",
                [id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO clause_ontology (standard_id, clause_id, concept_id) VALUES (?1, ?2, ?3)",
                rusqlite::params![id, format!("{}.1", id), id],
            )
            .unwrap();
        }
    }

    #[test]
    fn flags_testable_clauses_with_zero_edges_even_when_status_is_done() {
        // 验收 3：状态自述 done 但边数 0（级联清空后的历史库现场）→ 必须被体检抓到
        let conn = migrated();
        add_standard(&conn, "s1", 1, 0);
        conn.execute(
            "UPDATE standards SET clause_onto_status='done' WHERE standard_id='s1'",
            [],
        )
        .unwrap();
        let out = ontology_incomplete_standards_impl(&conn, &["s1".to_string()]).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["standard_id"], "s1");
        assert_eq!(out[0]["testable_clauses"], 1);
    }

    #[test]
    fn passes_when_edges_present_or_nothing_testable() {
        let conn = migrated();
        add_standard(&conn, "s1", 1, 1); // 有边 → 不报
        add_standard(&conn, "s2", 0, 0); // 无可测条款 → 0 边是真实状态，不报
        let out = ontology_incomplete_standards_impl(&conn, &["s1".to_string(), "s2".to_string()])
            .unwrap();
        assert!(out.is_empty(), "{:?}", out);
        // 未选标准 → 空（不炸 SQL）
        assert!(ontology_incomplete_standards_impl(&conn, &[])
            .unwrap()
            .is_empty());
        // 不存在的标准 → 跳过而非报错
        assert!(
            ontology_incomplete_standards_impl(&conn, &["nope".to_string()])
                .unwrap()
                .is_empty()
        );
    }

    /// delete_standard：级联清理无 FK 约束的派生数据（clause 向量 / scope_diff_log /
    /// review_provenance），全局 concept 向量保留，审计留痕
    #[test]
    fn test_delete_standard_cleans_orphaned_derived_data() {
        let mut conn = migrated();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('s1','r1','completed')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB 1','标准一')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_standards (alignment_id, standard_id) VALUES ('s1','s1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id) VALUES ('s1','s1','s1.1','i1')",
            [],
        )
        .unwrap();
        // 无 FK 约束的派生数据（此前删除后遗留的孤儿）
        conn.execute(
            "INSERT INTO scope_diff_log (session_id, standard_id, standard_no, ontology_verdict, hardcoded_verdict) VALUES ('s1','s1','GB 1','applies','applies')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO review_provenance (id, alignment_id, standard_id, clause_id, action) VALUES ('p1','s1','s1','s1.1','accept')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector) VALUES ('clause','s1#s1.1','m',2,X'0000000000000000')",
            [],
        )
        .unwrap();
        // 全局 concept 向量必须保留
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector) VALUES ('concept','k1','m',2,X'0000000000000000')",
            [],
        )
        .unwrap();

        delete_standard_impl(&mut conn, "s1").unwrap();

        for table in [
            "standards",
            "session_standards",
            "mappings",
            "scope_diff_log",
            "review_provenance",
        ] {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {}", table), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{} 应被清理", table);
        }
        let cl: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM embeddings WHERE collection='clause'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cl, 0, "clause 向量应被清理");
        let cp: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM embeddings WHERE collection='concept'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cp, 1, "concept 向量必须保留");
        let a: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action='standard_delete'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(a, 1, "删除应留审计记录");
    }
}
