// ============================================================================/
// db/timestamp.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::timestamp::request_timestamp_anchor_impl;
use trace_core::db::timestamp::TimestampToken;
use trace_core::db::DbState;
#[tauri::command]
pub fn request_timestamp_anchor(
    db: State<DbState>,
    tsa_url: String,
) -> Result<TimestampToken, String> {
    let url = tsa_url.trim().trim_end_matches('/').to_string();
    if url.is_empty() {
        return Err("TSA URL 为空".to_string());
    }
    let guard = db.lock();
    request_timestamp_anchor_impl(&guard, &url)
}
