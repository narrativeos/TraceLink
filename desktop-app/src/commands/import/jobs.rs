// ============================================================================/
// import/jobs.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use crate::worker;
use serde_json::{json, Value};
use std::path::Path;
use tauri::{AppHandle, Emitter, Manager, State};
use trace_core::db::DbState;
use trace_core::import::jobs::*;
use trace_core::import::{llm, traceview};

#[tauri::command]
pub fn start_standard_import_job(
    app: AppHandle,
    db: State<DbState>,
    items: Vec<ImportItem>,
) -> Result<Vec<String>, String> {
    if items.is_empty() {
        return Err("没有可导入的项目".into());
    }
    // LLM 配置校验
    {
        let conn = db.lock();
        let s = llm::load_settings(&conn)?;
        if s.base_url.is_empty() || s.model.is_empty() {
            return Err("LLM 未配置，请先在设置中配置模型".into());
        }
    }
    let conn = db.lock();
    let mut ids = Vec::new();
    for item in &items {
        // 报告类产物不能作为标准导入（纵深防御，前端预检已拦截）
        let path = Path::new(item.path.trim_end_matches('/'));
        if is_report_project(&conn, path) {
            return Err(format!(
                "「{}」为报告类型产物，请从「导入报告」导入",
                traceview::project_name_of(path)
            ));
        }
        let job_id = gen_job_id();
        let name = Path::new(item.path.trim_end_matches('/'))
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
             VALUES (?1, 'standard', ?2, ?3, 'queued', ?4)",
            rusqlite::params![job_id, item.path, name, item.dup_action],
        )
        .map_err(|e| e.to_string())?;
        ids.push(job_id);
    }
    // 锁内只读行（锁纪律：不持 DB 锁 emit，避免事件派发阻塞 worker 线程）
    let queued: Vec<Value> = ids.iter().filter_map(|id| job_row(&conn, id)).collect();
    drop(conn);
    // 立即推送「排队中」状态，前端面板可立刻展示全部排队任务（worker 串行执行，
    // 未取走的任务在开始 running 前不会有任何事件）
    for job in &queued {
        let _ = app.emit(PROGRESS_EVENT, job);
    }
    for id in &ids {
        enqueue(worker::context(&app), id);
    }
    Ok(ids)
}

#[tauri::command]
pub fn start_report_import_job(
    app: AppHandle,
    db: State<DbState>,
    items: Vec<ImportItem>,
) -> Result<Vec<String>, String> {
    if items.is_empty() {
        return Err("没有可导入的项目".into());
    }
    // LLM 配置校验
    {
        let conn = db.lock();
        let s = llm::load_settings(&conn)?;
        if s.base_url.is_empty() || s.model.is_empty() {
            return Err("LLM 未配置，请先在设置中配置模型".into());
        }
    }
    let conn = db.lock();
    let mut ids = Vec::new();
    for item in &items {
        let job_id = gen_job_id();
        let name = Path::new(item.path.trim_end_matches('/'))
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
             VALUES (?1, 'report', ?2, ?3, 'queued', ?4)",
            rusqlite::params![job_id, item.path, name, item.dup_action],
        )
        .map_err(|e| e.to_string())?;
        ids.push(job_id);
    }
    // 锁内只读行（锁纪律：不持 DB 锁 emit，避免事件派发阻塞 worker 线程）
    let queued: Vec<Value> = ids.iter().filter_map(|id| job_row(&conn, id)).collect();
    drop(conn);
    // 立即推送「排队中」状态，前端面板可立刻展示全部排队任务
    for job in &queued {
        let _ = app.emit(PROGRESS_EVENT, job);
    }
    for id in &ids {
        enqueue(worker::context(&app), id);
    }
    Ok(ids)
}

#[tauri::command]
pub fn resume_import_job(app: AppHandle, db: State<DbState>, job_id: String) -> Result<(), String> {
    let conn = db.lock();
    let status: String = conn
        .query_row("SELECT status FROM import_jobs WHERE job_id = ?1", [job_id.clone()], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    if !["failed", "interrupted", "cancelled"].contains(&status.as_str()) {
        return Err(format!("当前状态（{}）不可续跑", status));
    }
    conn.execute(
        "UPDATE import_jobs SET status='queued', error=NULL, updated_at=datetime('now') WHERE job_id = ?1",
        [job_id.clone()],
    )
    .map_err(|e| e.to_string())?;
    // 立即推送「排队中」状态，前端面板可立刻看到任务已重新入队
    emit_progress(crate::sink::sink(&app).as_ref(), &conn, &job_id);
    drop(conn);
    enqueue(worker::context(&app), &job_id);
    Ok(())
}

#[tauri::command]
pub fn cancel_import_job(app: AppHandle, db: State<DbState>, job_id: String) -> Result<(), String> {
    let conn = db.lock();
    conn.execute(
        "UPDATE import_jobs SET status='cancelled', updated_at=datetime('now')
         WHERE job_id = ?1 AND status IN ('queued','running')",
        [job_id.clone()],
    )
    .map_err(|e| e.to_string())?;
    emit_progress(crate::sink::sink(&app).as_ref(), &conn, &job_id);
    Ok(())
}

#[tauri::command]
pub fn delete_import_job(db: State<DbState>, job_id: String) -> Result<(), String> {
    let conn = db.lock();
    let status: String = conn
        .query_row("SELECT status FROM import_jobs WHERE job_id = ?1", [job_id.clone()], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    if status == "running" || status == "queued" {
        return Err("任务进行中，请先取消再删除".into());
    }
    conn.execute("DELETE FROM import_jobs WHERE job_id = ?1", [job_id.clone()])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn list_import_jobs(db: State<DbState>) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut stmt = conn
        .prepare(
            "SELECT job_id, kind, source_path, source_name, status, stage, stage_detail, total, done, dup_action, error, result_standard_id, result_report_id, created_at, updated_at, stage_log
             FROM import_jobs ORDER BY created_at DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "job_id": r.get::<_, String>(0)?,
                "kind": r.get::<_, String>(1)?,
                "source_path": r.get::<_, String>(2)?,
                "source_name": r.get::<_, Option<String>>(3)?,
                "status": r.get::<_, String>(4)?,
                "stage": r.get::<_, Option<String>>(5)?,
                "stage_detail": r.get::<_, Option<String>>(6)?,
                "total": r.get::<_, i64>(7)? as i32,
                "done": r.get::<_, i64>(8)? as i32,
                "dup_action": r.get::<_, Option<String>>(9)?,
                "error": r.get::<_, Option<String>>(10)?,
                "result_standard_id": r.get::<_, Option<String>>(11)?,
                "result_report_id": r.get::<_, Option<String>>(12)?,
                "created_at": r.get::<_, String>(13)?,
                "updated_at": r.get::<_, String>(14)?,
                "stage_log": r.get::<_, Option<String>>(15)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

#[tauri::command]
pub fn get_import_job(db: State<DbState>, job_id: String) -> Result<Option<Value>, String> {
    let conn = db.lock();
    Ok(job_row(&conn, &job_id))
}

#[tauri::command]
pub fn confirm_import_stage(
    db: State<DbState>,
    job_id: String,
    stage: String,
    actor: Option<String>,
) -> Result<Value, String> {
    let conn = db.lock();
    confirm_import_stage_impl(&conn, &job_id, &stage, actor)
}

#[tauri::command]
pub fn revise_report_item(
    db: State<DbState>,
    report_id: String,
    item_id: String,
    field: String,
    new_value: String,
    note: Option<String>,
    actor: Option<String>,
) -> Result<Value, String> {
    let conn = db.lock();
    revise_report_item_impl(&conn, &report_id, &item_id, &field, &new_value, note, actor)
}

#[tauri::command]
pub fn get_import_revisions(
    db: State<DbState>,
    target_type: String,
    target_id: String,
) -> Result<Value, String> {
    let conn = db.lock();
    get_import_revisions_impl(&conn, &target_type, &target_id)
}

#[tauri::command]
pub fn get_import_provenance(
    db: State<DbState>,
    target_type: String,
    target_id: String,
) -> Result<Option<Value>, String> {
    let conn = db.lock();
    Ok(get_import_provenance_impl(&conn, &target_type, &target_id))
}

#[tauri::command]
pub fn scan_traceview_projects(app: AppHandle) -> Result<Vec<Value>, String> {
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let root = home.join(".TraceView");
    Ok(traceview::scan_projects(&root)
        .into_iter()
        .map(|p| serde_json::to_value(p).unwrap_or(Value::Null))
        .collect())
}

#[tauri::command]
pub fn precheck_traceview_import(
    db: State<DbState>,
    paths: Vec<String>,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut out = Vec::new();
    for p in &paths {
        let clean = p.trim_end_matches('/');
        let path = Path::new(clean);
        let name =
            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.clone());
        // 报告类产物：不在标准导入列表提供（引导到「导入报告」）
        if is_report_project(&conn, path) {
            out.push(json!({
                "path": clean,
                "name": name,
                "ok": false,
                "is_report": true,
                "error": "报告类型产物，请从「导入报告」导入",
                "standard_no": Value::Null,
                "standard_name": Value::Null,
                "clause_count": 0,
                "dup": false,
                "dup_standard_id": Value::Null,
                "job_active": false,
            }));
            continue;
        }
        match traceview::parse_standard(path) {
            Ok(parsed) => {
                let dup_id: Option<String> = conn
                    .query_row(
                        "SELECT standard_id FROM standards WHERE standard_no = ?1",
                        [parsed.standard_no.clone()],
                        |r| r.get(0),
                    )
                    .ok();
                // 同路径是否已有排队/进行中的导入任务（避免重复提交）
                let job_active: bool = conn
                    .query_row(
                        "SELECT COUNT(*) FROM import_jobs WHERE source_path = ?1 AND status IN ('queued','running')",
                        [clean],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|n| n > 0)
                    .unwrap_or(false);
                out.push(json!({
                    "path": clean,
                    "name": name,
                    "ok": true,
                    "error": Value::Null,
                    "standard_no": parsed.standard_no,
                    "standard_name": parsed.standard_name,
                    "clause_count": parsed.clauses.len(),
                    "dup": dup_id.is_some(),
                    "dup_standard_id": dup_id,
                    "job_active": job_active,
                }));
            }
            Err(e) => out.push(json!({
                "path": clean,
                "name": name,
                "ok": false,
                "error": e,
                "standard_no": Value::Null,
                "standard_name": Value::Null,
                "clause_count": 0,
                "dup": false,
                "dup_standard_id": Value::Null,
                "job_active": false,
            })),
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn precheck_traceview_report_import(
    db: State<DbState>,
    paths: Vec<String>,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut out = Vec::new();
    for p in &paths {
        let clean = p.trim_end_matches('/');
        let name = Path::new(clean)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| p.clone());
        match traceview::parse_report(Path::new(clean)) {
            Ok(parsed) => {
                let dup_id: Option<String> = conn
                    .query_row(
                        "SELECT report_id FROM reports WHERE report_no = ?1",
                        [parsed.report_no.clone()],
                        |r| r.get(0),
                    )
                    .ok();
                // 同路径是否已有排队/进行中的导入任务（避免重复提交）
                let job_active: bool = conn
                    .query_row(
                        "SELECT COUNT(*) FROM import_jobs WHERE source_path = ?1 AND status IN ('queued','running')",
                        [clean],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|n| n > 0)
                    .unwrap_or(false);
                out.push(json!({
                    "path": clean,
                    "name": name,
                    "ok": true,
                    "error": Value::Null,
                    "report_no": parsed.report_no,
                    "page_count": parsed.page_count,
                    "content_length": parsed.content.chars().count(),
                    "dup": dup_id.is_some(),
                    "dup_report_id": dup_id,
                    "job_active": job_active,
                }));
            }
            Err(e) => out.push(json!({
                "path": clean,
                "name": name,
                "ok": false,
                "error": e,
                "report_no": Value::Null,
                "page_count": 0,
                "content_length": 0,
                "dup": false,
                "dup_report_id": Value::Null,
                "job_active": false,
            })),
        }
    }
    Ok(out)
}
