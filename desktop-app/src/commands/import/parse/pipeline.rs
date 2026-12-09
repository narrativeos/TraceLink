// ============================================================================/
// import/parse/pipeline.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use crate::worker;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};
use trace_core::db::parse_artifacts::{self};
use trace_core::db::DbState;
use trace_core::import::jobs::job_row;
use trace_core::import::jobs::PROGRESS_EVENT;
#[tauri::command]
pub fn start_parse_job(
    app: AppHandle,
    db: State<DbState>,
    pdf_path: String,
    doc_name: Option<String>,
    force: Option<bool>,
) -> Result<Value, String> {
    let path = pdf_path.trim();
    if path.is_empty() {
        return Err("未选择文件".into());
    }
    let p = std::path::Path::new(path);
    if !p.is_file() {
        return Err(format!("文件不存在: {path}"));
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !matches!(ext.as_str(), "pdf" | "png" | "jpg" | "jpeg") {
        return Err(format!("暂不支持的文件类型 .{ext}（解析链路 P0 支持 pdf/png/jpg）"));
    }
    let name = doc_name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| {
        p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "document".into())
    });
    let job_id = trace_core::import::jobs::gen_job_id();
    {
        let conn = db.lock();
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, source_name, status, dup_action)
             VALUES (?1, 'parse', ?2, ?3, 'queued', ?4)",
            rusqlite::params![
                job_id,
                path,
                name,
                if force.unwrap_or(false) { "force" } else { "overwrite" }
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    trace_core::import::jobs::enqueue(worker::context(&app), &job_id);
    let job = {
        let conn = db.lock();
        job_row(&conn, &job_id)
    };
    if let Some(ref job) = job {
        let _ = app.emit(PROGRESS_EVENT, job.clone());
    }
    Ok(json!({ "job_id": job_id, "doc_name": name }))
}

#[tauri::command]
pub fn list_parse_artifacts(db: State<DbState>, limit: Option<i64>) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut rows = parse_artifacts::list(&conn, limit.unwrap_or(50).clamp(1, 500))
        .map_err(|e| e.to_string())?;
    for r in rows.iter_mut() {
        let present = r
            .get("doc_id")
            .and_then(|d| d.as_str())
            .map(|d| parse_artifacts::artifacts_present(&conn, d))
            .unwrap_or(false);
        r["artifacts_present"] = json!(present);
    }
    Ok(rows)
}

#[tauri::command]
pub fn get_parse_artifact(db: State<DbState>, doc_id: String) -> Result<Value, String> {
    let conn = db.lock();
    let mut row = parse_artifacts::get(&conn, &doc_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("未找到解析产物: {doc_id}"))?;
    let present = parse_artifacts::artifacts_present(&conn, &doc_id);
    row["artifacts_present"] = json!(present);
    if !present {
        row["cleanup_note"] = json!("产物文件已清理或丢失：无法复现该次解析（对齐侧溯源会断）");
    }
    Ok(row)
}
