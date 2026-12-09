// ============================================================================/
// db/secret.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::secret::secret_storage_mode;
use trace_core::db::secret::SecretStorage;
use trace_core::db::secret::*;
use trace_core::db::DbState;
#[tauri::command]
pub fn get_secret(state: State<DbState>, key: String) -> Result<Option<String>, String> {
    let conn = state.lock();
    secret_get(&KeyringBackend, &conn, &key)
}

#[tauri::command]
pub fn set_secret(
    state: State<DbState>,
    key: String,
    value: String,
) -> Result<SecretStorage, String> {
    let conn = state.lock();
    secret_set(&KeyringBackend, &conn, &key, &value)
}

#[tauri::command]
pub fn delete_secret(state: State<DbState>, key: String) -> Result<(), String> {
    let conn = state.lock();
    secret_delete(&KeyringBackend, &conn, &key)
}

#[tauri::command]
pub fn secret_storage_mode_cmd(state: State<DbState>) -> Result<SecretStorage, String> {
    let conn = state.lock();
    secret_storage_mode(&conn)
}
