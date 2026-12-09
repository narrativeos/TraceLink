// ============================================================================/
// db/scope_diff.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::Value;
use tauri::State;
use trace_core::db::scope_diff::insert;
use trace_core::db::scope_diff::{list, stats};
use trace_core::db::DbState;
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn log_scope_diff(
    db: State<DbState>,
    session_id: Option<String>,
    standard_id: String,
    standard_no: Option<String>,
    ontology_verdict: String,
    hardcoded_verdict: String,
    ontology_detail: Option<String>,
    hardcoded_detail: Option<String>,
) -> Result<(), String> {
    let conn = db.lock();
    insert(
        &conn,
        session_id.as_deref(),
        &standard_id,
        standard_no.as_deref(),
        &ontology_verdict,
        &hardcoded_verdict,
        ontology_detail.as_deref(),
        hardcoded_detail.as_deref(),
    )
}

#[tauri::command]
pub fn list_scope_diff_log(
    db: State<DbState>,
    session_id: Option<String>,
    only_diffs: Option<bool>,
    limit: Option<i32>,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    list(&conn, session_id.as_deref(), only_diffs.unwrap_or(false), limit.unwrap_or(100))
}

#[tauri::command]
pub fn scope_diff_stats(db: State<DbState>) -> Result<Value, String> {
    let conn = db.lock();
    stats(&conn)
}
