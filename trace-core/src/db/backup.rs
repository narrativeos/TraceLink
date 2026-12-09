// ============================================================================
// 备份与恢复演练（WP-42，R6 信任线）：
// - backup_database：备份数据库文件 + WAL checkpoint（一致快照）+ sha256 校验和
//   （sidecar 文件）+ 保留策略（保留最近 N 份，删最旧）。
// - verify_backup：恢复演练 —— 只读打开备份，跑 PRAGMA integrity_check + 校验 sha256。
// - list_backups：列出所有备份（时间戳 + 校验和）。
//
// 诚实边界（R-I8）：恢复演练只验证「备份文件是合法 SQLite 库 + 校验和匹配」，
// 不验证「备份数据完整可恢复业务」（那需要真实恢复 + 业务校验，超出本工单）。
// ============================================================================
use serde::Serialize;

/// 保留策略：保留最近 N 份备份（含本次），超出则删除最旧的（含 sidecar 文件）。
const BACKUP_RETENTION: usize = 7;

/// 备份文件名前缀（用于识别备份文件）。
pub const BACKUP_PREFIX: &str = "tracelink_backup_";

#[derive(Serialize)]
pub struct BackupResult {
    pub path: String,
    pub checksum: String,
}

#[derive(Serialize)]
pub struct BackupVerifyResult {
    pub path: String,
    pub checksum_ok: bool,
    pub integrity_ok: bool,
    pub integrity_detail: String,
}

#[derive(Serialize)]
pub struct BackupInfo {
    pub path: String,
    pub name: String,
    pub checksum: Option<String>,
}

/// 备份数据库文件：WAL checkpoint（一致快照）→ 拷贝 → sha256 校验和（sidecar）→ 保留策略。
/// 恢复演练：只读打开备份文件，跑 PRAGMA integrity_check + 校验 sha256。
/// 列出所有备份（按时间戳降序，最新的在前）。
/// 计算文件的 sha256 校验和（十六进制小写）。
pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(|e| e.to_string())?;
    let result = hasher.finalize();
    Ok(result.iter().map(|b| format!("{b:02x}")).collect())
}

/// 应用保留策略：保留最近 N 份备份，删除最旧的（含 sidecar 文件）。
pub fn prune_old_backups(app_data_dir: &std::path::Path) -> Result<(), String> {
    let mut backups: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(app_data_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(BACKUP_PREFIX) && name.ends_with(".db") {
            backups.push((name, entry.path()));
        }
    }
    backups.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in backups.into_iter().skip(BACKUP_RETENTION) {
        let _ = std::fs::remove_file(&path);
        let sidecar = path.with_file_name(format!(
            "{}.sha256",
            path.file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_file(&sidecar);
    }
    Ok(())
}

/// 恢复演练核心（conn 版，供测试与命令复用）：只读打开备份文件，跑 PRAGMA integrity_check + 校验 sha256。
pub fn verify_backup_impl(path: &str) -> Result<BackupVerifyResult, String> {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return Err(format!("备份文件不存在：{path}"));
    }

    // 1. 校验 sha256（sidecar 文件必须存在，否则无法验证完整性 —— 诚实报错）
    let sidecar_path = p.with_file_name(format!(
        "{}.sha256",
        p.file_name().unwrap().to_string_lossy()
    ));
    let checksum_ok = if sidecar_path.exists() {
        let expected = std::fs::read_to_string(&sidecar_path).map_err(|e| e.to_string())?;
        let expected_hash = expected.split_whitespace().next().unwrap_or("");
        let actual = sha256_file(p)?;
        actual == expected_hash
    } else {
        return Err("备份文件缺少 .sha256 校验和文件，无法验证完整性".to_string());
    };

    // 2. 只读打开备份文件，跑 PRAGMA integrity_check
    let conn = rusqlite::Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;

    Ok(BackupVerifyResult {
        path: path.to_string(),
        checksum_ok,
        integrity_ok: integrity == "ok",
        integrity_detail: integrity,
    })
}

pub fn list_backups_impl(_db: &crate::db::DbState) -> Result<Vec<BackupInfo>, String> {
    let home = crate::paths::resolve(None).map_err(|e| e.to_string())?;
    let backups_dir = crate::paths::backups_dir(&home.root);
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

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/backup.rs → impl）----
pub fn backup_database_impl(db: &crate::db::DbState) -> Result<BackupResult, String> {
    let state = db;
    // checkpoint WAL，确保所有数据在主库文件里（一致的快照）
    {
        let guard = state.lock();
        guard
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|e| format!("WAL checkpoint 失败：{e}"))?;
    }

    let home = crate::paths::resolve(None)?;
    let db_path = crate::paths::db_path(&home.root);
    let backups_dir = crate::paths::backups_dir(&home.root);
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

    Ok(BackupResult {
        path: backup_path.to_string_lossy().to_string(),
        checksum,
    })
}

#[cfg(test)]
#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("wp42_backup_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_file_matches_known() {
        let dir = temp_dir("sha256");
        let f = dir.join("hello.txt");
        std::fs::write(&f, b"hello").unwrap();
        assert_eq!(
            sha256_file(&f).unwrap(),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_keeps_latest_n() {
        let dir = temp_dir("prune");
        for i in 0..9 {
            let name = format!("{BACKUP_PREFIX}20260928_12000{i}.db");
            std::fs::write(dir.join(&name), b"db").unwrap();
            std::fs::write(dir.join(format!("{name}.sha256")), "abc  x\n").unwrap();
        }
        prune_old_backups(&dir).unwrap();
        assert!(!dir
            .join(format!("{BACKUP_PREFIX}20260928_120000.db"))
            .exists());
        assert!(!dir
            .join(format!("{BACKUP_PREFIX}20260928_120001.db"))
            .exists());
        assert!(dir
            .join(format!("{BACKUP_PREFIX}20260928_120002.db"))
            .exists());
        assert!(dir
            .join(format!("{BACKUP_PREFIX}20260928_120008.db"))
            .exists());
        assert!(!dir
            .join(format!("{BACKUP_PREFIX}20260928_120000.db.sha256"))
            .exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_backup_detects_tamper() {
        let dir = temp_dir("verify");
        let db_path = dir.join("test.db");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES(1);")
                .unwrap();
        }
        let backup_path = dir.join("tracelink_backup_20260928_120000.db");
        std::fs::copy(&db_path, &backup_path).unwrap();
        let checksum = sha256_file(&backup_path).unwrap();
        std::fs::write(
            dir.join("tracelink_backup_20260928_120000.db.sha256"),
            format!("{checksum}  tracelink_backup_20260928_120000.db\n"),
        )
        .unwrap();

        let r = verify_backup_impl(&backup_path.to_string_lossy()).unwrap();
        assert!(r.checksum_ok, "未篡改时校验和应匹配");
        assert!(r.integrity_ok, "合法 SQLite 库 integrity_check 应为 ok");

        let mut bytes = std::fs::read(&backup_path).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xff;
        std::fs::write(&backup_path, &bytes).unwrap();
        let r = verify_backup_impl(&backup_path.to_string_lossy()).unwrap();
        assert!(!r.checksum_ok, "篡改后校验和应不匹配");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
