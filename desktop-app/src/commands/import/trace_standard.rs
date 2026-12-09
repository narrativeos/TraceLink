// ============================================================================/
// import/trace_standard.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::{json, Value};
use trace_core::import::trace_standard::resolve_repo_root;
use trace_core::import::trace_standard::sync_trace_standard_impl;
use trace_core::import::trace_standard::SyncResult;
#[tauri::command]
pub fn sync_trace_standard(
    db: tauri::State<trace_core::db::DbState>,
    repo: Option<String>,
) -> Result<SyncResult, String> {
    let root = resolve_repo_root(repo.as_deref())?;
    let mut conn = db.lock();
    sync_trace_standard_impl(&mut conn, &root)
}

#[tauri::command]
pub fn trace_standard_status(
    db: tauri::State<trace_core::db::DbState>,
    repo: Option<String>,
) -> Result<Value, String> {
    let root = resolve_repo_root(repo.as_deref())?;
    let conn = db.lock();
    let synced: Vec<Value> = {
        let mut stmt = conn
            .prepare(
                "SELECT standard_id, standard_no, standard_name, trace_standard_snapshot
                 FROM standards WHERE trace_standard_snapshot IS NOT NULL ORDER BY standard_no",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(json!({
                    "standard_id": r.get::<_, String>(0)?,
                    "standard_no": r.get::<_, String>(1)?,
                    "standard_name": r.get::<_, String>(2)?,
                    "snapshot": r.get::<_, Option<String>>(3)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    Ok(json!({
        "repoRoot": root.display().to_string(),
        "repoExists": root.is_dir(),
        "syncedCount": synced.len(),
        "synced": synced,
    }))
}
