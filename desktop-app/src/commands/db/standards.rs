// ============================================================================/
// db/standards.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::{Emitter, Manager, State};
use trace_core::db::standards::delete_standard_impl;
use trace_core::db::standards::generate_check_templates_inner;
use trace_core::db::standards::get_check_templates_conn;
use trace_core::db::standards::get_standard_impl;
use trace_core::db::standards::ontology_incomplete_standards_impl;
use trace_core::db::standards::save_check_templates_conn;
use trace_core::db::standards::ClauseDTO;
use trace_core::db::standards::StandardDTO;
use trace_core::db::DbState;
#[tauri::command]
pub fn save_standard(db: State<DbState>, standard: StandardDTO) -> Result<String, String> {
    let conn = db.lock();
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
    Ok(standard.standard_id)
}

#[tauri::command]
pub fn save_clauses(
    db: State<DbState>,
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

#[tauri::command]
pub fn get_standard(
    db: State<DbState>,
    standard_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock();
    get_standard_impl(&conn, &standard_id)
}

#[tauri::command]
pub fn rerun_standard_ontology(
    app: tauri::AppHandle,
    db: State<DbState>,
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
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("standard-onto-rerun".into())
        .spawn(move || {
            let state = app2.state::<DbState>();
            let emit = |v: &serde_json::Value| {
                let _ = app2.emit("standard://ontology-progress", v);
            };
            match trace_core::import::maintenance::run_standard_ontology_stage(
                &state,
                &standard_id,
                emit,
            ) {
                Ok(()) => trace_core::import::blog::log(&format!(
                    "[rerun] 标准 {} 本体标引完成",
                    standard_id
                )),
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

#[tauri::command]
pub fn list_standards(db: State<DbState>) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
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
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_standard(db: State<DbState>, standard_id: String) -> Result<(), String> {
    let mut conn = db.lock();
    delete_standard_impl(&mut conn, &standard_id)
}

#[tauri::command]
pub fn get_standard_pdf_path(
    app: tauri::AppHandle,
    db: State<DbState>,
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
            crate::commands::db::allow_asset_path(&app, &p);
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
    let resolved = trace_core::import::traceview::resolve_pdf_path_from_source(&sf);
    if let Some(v) = &resolved {
        crate::commands::db::allow_asset_path_from_info(&app, v);
    }
    Ok(resolved)
}

#[tauri::command]
pub fn get_check_templates(
    db: State<DbState>,
    standard_id: String,
    clause_id: String,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    get_check_templates_conn(&conn, &standard_id, &clause_id)
}

#[tauri::command]
pub fn save_check_templates(
    db: State<DbState>,
    standard_id: String,
    clause_id: String,
    templates: Vec<serde_json::Value>,
    source: String,
) -> Result<(), String> {
    let conn = db.lock();
    save_check_templates_conn(&conn, &standard_id, &clause_id, &templates, &source)
}

#[tauri::command]
pub fn generate_check_templates(db: State<DbState>, standard_id: String) -> Result<usize, String> {
    let conn = db.lock();
    generate_check_templates_inner(&conn, &standard_id)
}

#[tauri::command]
pub fn save_verification_plan(db: State<DbState>, plan: serde_json::Value) -> Result<(), String> {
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

#[tauri::command]
pub fn save_verification_plans(
    db: State<DbState>,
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

#[tauri::command]
pub fn get_verification_plans(
    db: State<DbState>,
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

#[tauri::command]
pub fn update_verification_plan(
    db: State<DbState>,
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
    let sql = format!("UPDATE verification_plans SET {} WHERE plan_id = ?", sets.join(", "));
    let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
    conn.execute(&sql, param_refs.as_slice()).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn delete_verification_plans(db: State<DbState>, session_id: String) -> Result<(), String> {
    let conn = db.lock();
    conn.execute(
        "DELETE FROM verification_plans WHERE session_id = ?1",
        rusqlite::params![session_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn check_ontology_integrity(
    db: State<DbState>,
    standard_ids: Vec<String>,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    ontology_incomplete_standards_impl(&conn, &standard_ids)
}
