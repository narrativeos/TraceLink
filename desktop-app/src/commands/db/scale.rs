// ============================================================================/
// db/scale.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::Value;
use tauri::State;
use trace_core::db::scale::scale_metrics;
use trace_core::db::DbState;
#[tauri::command]
pub fn db_scale_metrics(db: State<DbState>) -> Result<Value, String> {
    let conn = db.lock();
    scale_metrics(&conn)
}
