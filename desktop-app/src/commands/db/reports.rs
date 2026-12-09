// ============================================================================/
// db/reports.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::{Emitter, Manager, State};
use trace_core::db::reports::delete_report_impl;
use trace_core::db::reports::get_report_impl;
use trace_core::db::reports::save_report_impl;
use trace_core::db::DbState;
#[tauri::command]
pub fn save_report(db: State<DbState>, report: serde_json::Value) -> Result<String, String> {
    let conn = db.lock();
    save_report_impl(&conn, &report)
}

#[tauri::command]
pub fn save_report_items(
    db: State<DbState>,
    report_id: String,
    items: Vec<serde_json::Value>,
) -> Result<(), String> {
    let conn = db.lock();
    for item in &items {
        conn.execute(
            "INSERT OR REPLACE INTO report_items (item_id, report_id, name, section_ref, page_no, test_method, item_conclusion, measured_values, table_data)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            rusqlite::params![
                item.get("item_id").and_then(|v| v.as_str()).unwrap_or(""),
                report_id,
                item.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                item.get("section_ref").and_then(|v| v.as_str()),
                item.get("page_no").and_then(|v| v.as_i64()).map(|v| v as i32),
                item.get("test_method").and_then(|v| v.as_str()),
                item.get("item_conclusion").and_then(|v| v.as_str()),
                item.get("measured_values").and_then(|v| serde_json::to_string(v).ok()),
                item.get("table_data").and_then(|v| serde_json::to_string(v).ok()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn get_report(
    db: State<DbState>,
    report_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock();
    get_report_impl(&conn, &report_id)
}

#[tauri::command]
pub fn rerun_report_ontology(
    app: tauri::AppHandle,
    db: State<DbState>,
    report_id: String,
) -> Result<(), String> {
    // 校验报告存在
    {
        let conn = db.lock();
        conn.query_row(
            "SELECT 1 FROM reports WHERE report_id=?1",
            rusqlite::params![report_id],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|_| format!("报告不存在: {}", report_id))?;
    }
    // worker 线程异步执行（LLM 调用耗时，不阻塞主线程）
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("report-onto-rerun".into())
        .spawn(move || {
            let state = app2.state::<DbState>();
            let emit = |v: &serde_json::Value| {
                let _ = app2.emit("report://ontology-progress", v);
            };
            match trace_core::import::report_ingest::run_report_ontology_stage(
                &state, &report_id, emit,
            ) {
                Ok(n) => trace_core::import::blog::log(&format!(
                    "[rerun] 报告 {} 本体标引完成（{} 条标引）",
                    report_id, n
                )),
                Err(e) => {
                    let conn = state.lock();
                    let _ = conn.execute(
                        "UPDATE reports SET report_onto_status='failed' WHERE report_id=?1",
                        rusqlite::params![report_id],
                    );
                    eprintln!("[rerun] 报告 {} 本体标引失败: {}", report_id, e);
                }
            }
        })
        .map_err(|e| format!("启动重跑线程失败: {}", e))?;
    Ok(())
}

#[tauri::command]
pub fn get_report_pdf_path(
    app: tauri::AppHandle,
    db: State<DbState>,
    report_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock();
    let (pdf_path, source_file): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT pdf_path, source_file FROM reports WHERE report_id = ?1",
            rusqlite::params![report_id],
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
pub fn list_reports(db: State<DbState>) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    let mut stmt = conn
        .prepare("SELECT report_id, report_no, product_name, voltage_class, created_at FROM reports ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(serde_json::json!({
                "report_id": row.get::<_, String>(0)?,
                "report_no": row.get::<_, String>(1)?,
                "product_name": row.get::<_, Option<String>>(2)?,
                "voltage_class": row.get::<_, Option<String>>(3)?,
                "created_at": row.get::<_, String>(4)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_report(db: State<DbState>, report_id: String) -> Result<(), String> {
    let mut conn = db.lock();
    delete_report_impl(&mut conn, &report_id)
}
