// ============================================================================/
// db/determinism.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::determinism::compare_matrix_determinism_impl;
use trace_core::db::determinism::DeterminismReport;
use trace_core::db::DbState;
#[tauri::command]
pub fn compare_matrix_determinism(
    db: State<DbState>,
    alignment_ids: Vec<String>,
) -> Result<DeterminismReport, String> {
    let guard = db.lock();
    compare_matrix_determinism_impl(&guard, &alignment_ids)
}
