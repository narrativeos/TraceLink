// ============================================================================/
// db/snapshot.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::snapshot::verify_integrity_impl;
use trace_core::db::snapshot::IntegrityReport;
use trace_core::db::DbState;
#[tauri::command]
pub fn verify_integrity(db: State<DbState>) -> Result<IntegrityReport, String> {
    let guard = db.lock();
    verify_integrity_impl(&guard)
}
