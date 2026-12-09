// ============================================================================/
// db/backup.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::{AppHandle, Manager, State};
use trace_core::db::backup::BackupInfo;
use trace_core::db::backup::BackupResult;
use trace_core::db::backup::BackupVerifyResult;
use trace_core::db::backup::BACKUP_PREFIX;
use trace_core::db::backup::*;
use trace_core::db::DbState;
#[tauri::command]
pub fn backup_database(app: AppHandle, state: State<DbState>) -> Result<BackupResult, String> {
    // checkpoint WAL，确保所有数据在主库文件里（一致的快照）
    {
        let guard = state.lock();
        guard
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|e| format!("WAL checkpoint 失败：{e}"))?;
    }

    let home = trace_core::paths::resolve(app.path().app_data_dir().ok().as_deref())?;
    let db_path = trace_core::paths::db_path(&home.root);
    let backups_dir = trace_core::paths::backups_dir(&home.root);
    std::fs::create_dir_all(&backups_dir).map_err(|e| e.to_string())?;

    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let backup_name = format!("{BACKUP_PREFIX}{timestamp}.db");
    let backup_path = backups_dir.join(&backup_name);

    std::fs::copy(&db_path, &backup_path).map_err(|e| e.to_string())?;

    // 计算 sha256 校验和，写入 sidecar 文件（格式同 sha256sum：<hash>  <filename>）
    let checksum = sha256_file(&backup_path)?;
    let sidecar_path = backup_path.with_file_name(format!("{backup_name}.sha256"));
    std::fs::write(&sidecar_path, format!("{checksum}  {backup_name}\n"))
        .map_err(|e| e.to_string())?;

    // 应用保留策略：保留最近 N 份，删除最旧的
    prune_old_backups(&backups_dir)?;

    Ok(BackupResult { path: backup_path.to_string_lossy().to_string(), checksum })
}

#[tauri::command]
pub fn verify_backup(path: String) -> Result<BackupVerifyResult, String> {
    trace_core::db::backup::verify_backup_impl(&path)
}

#[tauri::command]
pub fn list_backups(app: AppHandle) -> Result<Vec<BackupInfo>, String> {
    let home = trace_core::paths::resolve(app.path().app_data_dir().ok().as_deref())?;
    let backups_dir = trace_core::paths::backups_dir(&home.root);
    let mut backups = Vec::new();
    let Ok(rd) = std::fs::read_dir(&backups_dir) else {
        return Ok(backups); // 还没做过备份 ⇒ 空列表，不是错误
    };
    for entry in rd {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(BACKUP_PREFIX) && name.ends_with(".db") {
            let sidecar = entry.path().with_file_name(format!("{name}.sha256"));
            let checksum = if sidecar.exists() {
                std::fs::read_to_string(&sidecar)
                    .ok()
                    .and_then(|s| s.split_whitespace().next().map(|s| s.to_string()))
            } else {
                None
            };
            backups.push(BackupInfo {
                path: entry.path().to_string_lossy().to_string(),
                name,
                checksum,
            });
        }
    }
    backups.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(backups)
}
