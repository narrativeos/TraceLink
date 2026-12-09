// ============================================================================/
// db/eval.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use rusqlite::Connection;
use serde_json::Value;
use tauri::State;
use trace_core::db::eval::add_eval_label;
use trace_core::db::eval::compute_session_eval_metrics;
use trace_core::db::eval::list_eval_labels;
use trace_core::db::DbState;
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn add_eval_label_cmd(
    db: State<DbState>,
    alignment_id: String,
    standard_no: String,
    clause_id: String,
    expected_status: Option<String>,
    expected_match: Option<bool>,
    labeler: Option<String>,
    note: Option<String>,
) -> Result<(), String> {
    let guard = db.lock();
    let conn: &Connection = &guard;
    add_eval_label(
        conn,
        &alignment_id,
        &standard_no,
        &clause_id,
        expected_status.as_deref(),
        expected_match,
        labeler.as_deref(),
        note.as_deref(),
    )
}

#[tauri::command]
pub fn list_eval_labels_cmd(
    db: State<DbState>,
    alignment_id: String,
) -> Result<Vec<Value>, String> {
    let guard = db.lock();
    let conn: &Connection = &guard;
    list_eval_labels(conn, &alignment_id)
}

#[tauri::command]
pub fn compute_session_eval_metrics_cmd(
    db: State<DbState>,
    alignment_id: String,
) -> Result<Value, String> {
    let guard = db.lock();
    let conn: &Connection = &guard;
    let m = compute_session_eval_metrics(conn, &alignment_id)?;
    Ok(m.to_json())
}
