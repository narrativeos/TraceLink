//! WP-32 密钥入 OS 钥匙串 —— API key / 签名私钥不再落明文 SQLite。
//!
//! 设计要点（`REMEDIATION_PLAN.md` WP-32 卡 + D-3 跨平台 + R2 出口「迁移有回退路径」）：
//!  * **跨平台 OS 钥匙串**：用 `keyring` crate（macOS Keychain / Windows 凭据管理器 /
//!    Linux Secret Service），满足 D-3 跨平台承诺（不用 macOS 专用 `security-framework`）。
//!  * **只存密钥、不存其它**：非敏感设置（baseURL / model 等）仍留 `settings` 表；
//!    只有 apiKey / embeddingApiKey（及未来的签名私钥）走本模块。
//!  * **降级回退必须显式**（用户裁定 2026-10-05）：keyring 不可用（如 Linux 无 Secret
//!    Service / 无桌面会话）时，密钥降级存 `settings` 表的 `tracelink.secrets.*` 键（明文），
//!    [`secret_storage_mode`] 据此如实报 `Blob`（「明文存储」），能力声明不得声称「已入钥匙串」
//!    （红线 R-I8：不超前于控制声明）。
//!  * **一次性迁移**：[`migrate_llm_secrets`] 把历史 `tracelink.llm.settings` blob 里的
//!    apiKey / embeddingApiKey 抽到密钥存储（keyring 或 blob 回退），并从 blob 清除 ——
//!    幂等（迁过之后 blob 里不再有这两个字段）。
//!
//! 诚实声明：本模块不改变「防不住本机 owner」这条信任上限（R-I9）—— 钥匙串防的是
//! 「库文件被同步 / 拷贝 / 备份外泄时密钥跟着走」，不防本机使用者直接调 API 读密钥。

use serde::Serialize;

/// keyring 服务名（用应用 identifier，与 tauri.conf.json 一致）。
const KEYRING_SERVICE: &str = "com.narrativeos.tracelink";
/// blob 回退键前缀（keyring 不可用时密钥落 settings 表，键 = 前缀 + 逻辑键名）。
const BLOB_PREFIX: &str = "tracelink.secrets.";
/// LLM 设置 blob 键（apiKey / embeddingApiKey 历史所在）。
const LLM_BLOB_KEY: &str = "tracelink.llm.settings";

/// 密钥当前存储位置（能力声明如实反映用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SecretStorage {
    /// 存于 OS 钥匙串（keyring 可用）。
    Keychain,
    /// keyring 不可用，降级存 SQLite blob（明文）。
    Blob,
}

fn blob_key(logical: &str) -> String {
    format!("{BLOB_PREFIX}{logical}")
}

/// 从 settings 表读一个 blob 回退密钥（不存在返回 None）。
fn blob_get(conn: &rusqlite::Connection, logical: &str) -> Result<Option<String>, String> {
    let k = blob_key(logical);
    match conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        rusqlite::params![k],
        |row| row.get::<_, String>(0),
    ) {
        Ok(v) => Ok(Some(v)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// 密钥后端抽象：生产用 OS 钥匙串（[`KeyringBackend`]），测试用内存 mock。
/// 抽象出后端是为了让「keyring 可用 / 不可用」两条路径都可确定性测试，不依赖真实 OS
/// 钥匙串状态（测试环境里 Keychain 可能锁定 / 无 GUI 会话，读写行为不确定）。
pub trait SecretBackend {
    /// 读密钥。`Ok(Some)` = 命中；`Ok(None)` = 后端可用但无此条目；`Err` = 后端不可用。
    fn get(&self, logical: &str) -> Result<Option<String>, String>;
    /// 写密钥。`Ok` = 成功入后端；`Err` = 后端不可用（调用方降级 blob）。
    fn set(&self, logical: &str, value: &str) -> Result<(), String>;
    /// 删密钥（幂等；后端不可用时静默忽略，blob 侧由调用方删）。
    fn delete(&self, logical: &str);
}

/// 生产后端：跨平台 OS 钥匙串（macOS Keychain / Windows 凭据管理器 / Linux Secret Service）。
pub struct KeyringBackend;

impl SecretBackend for KeyringBackend {
    fn get(&self, logical: &str) -> Result<Option<String>, String> {
        match keyring::Entry::new(KEYRING_SERVICE, logical).and_then(|e| e.get_password()) {
            Ok(pw) => Ok(Some(pw)),
            // NoEntry = 钥匙串可用但无此条目
            Err(keyring::Error::NoEntry) => Ok(None),
            // 其它（NoStorageAccess / PlatformFailure 等）= 后端不可用
            Err(e) => Err(format!("keyring 读取失败: {e}")),
        }
    }
    fn set(&self, logical: &str, value: &str) -> Result<(), String> {
        keyring::Entry::new(KEYRING_SERVICE, logical)
            .and_then(|e| e.set_password(value))
            .map_err(|e| format!("keyring 写入失败: {e}"))
    }
    fn delete(&self, logical: &str) {
        let _ = keyring::Entry::new(KEYRING_SERVICE, logical).and_then(|e| e.delete_credential());
    }
}

/// 读密钥：优先后端（keyring），`Ok(None)` 或 `Err`（后端不可用）都回退 blob。
pub fn secret_get<B: SecretBackend>(
    backend: &B,
    conn: &rusqlite::Connection,
    logical: &str,
) -> Result<Option<String>, String> {
    match backend.get(logical) {
        Ok(Some(pw)) => Ok(Some(pw)),
        Ok(None) => blob_get(conn, logical),
        Err(e) => {
            eprintln!("[secret] {e}，回退 blob（{logical}）");
            blob_get(conn, logical)
        }
    }
}

/// 写密钥：优先后端（keyring），失败降级 blob。返回实际存储位置。
///
/// **健壮性关键**：keyring 写入「成功」后必须**验证读回一致**才清 blob。无头 / 测试环境里
/// keychain 可能写成功但读不到（会话 / 锁定状态不一致）——若此时清掉 blob，密钥即丢失。
/// 读回失败则保留 blob 作备份（降级 `Blob`），保证密钥永不丢。
pub fn secret_set<B: SecretBackend>(
    backend: &B,
    conn: &rusqlite::Connection,
    logical: &str,
    value: &str,
) -> Result<SecretStorage, String> {
    match backend.set(logical, value) {
        Ok(()) => match backend.get(logical) {
            // 读回一致：确认 keyring 可用且可读，清掉 blob 旧值，单一来源
            Ok(Some(readback)) if readback == value => {
                let k = blob_key(logical);
                conn.execute("DELETE FROM settings WHERE key = ?1", rusqlite::params![k])
                    .map_err(|e| e.to_string())?;
                Ok(SecretStorage::Keychain)
            }
            // 读回失败 / 不一致：保留 blob 作备份（降级），避免密钥丢失
            other => {
                if let Err(e) = other {
                    eprintln!("[secret] keyring 读回失败，保留 blob 备份（{logical}）: {e}");
                }
                let k = blob_key(logical);
                conn.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                    rusqlite::params![k, value],
                )
                .map_err(|e| e.to_string())?;
                Ok(SecretStorage::Blob)
            }
        },
        Err(e) => {
            eprintln!("[secret] keyring 写入失败，降级 blob（{logical}）: {e}");
            let k = blob_key(logical);
            conn.execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                rusqlite::params![k, value],
            )
            .map_err(|e| e.to_string())?;
            Ok(SecretStorage::Blob)
        }
    }
}

/// 删密钥：后端 + blob 都删（幂等）。
pub fn secret_delete<B: SecretBackend>(
    backend: &B,
    conn: &rusqlite::Connection,
    logical: &str,
) -> Result<(), String> {
    backend.delete(logical);
    let k = blob_key(logical);
    conn.execute("DELETE FROM settings WHERE key = ?1", rusqlite::params![k])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 当前密钥存储位置：由实际状态派生（不维护独立标志，避免标志与实况漂移）。
/// blob 里存在任何 `tracelink.secrets.*` 键 ⇒ 有密钥降级明文 ⇒ `Blob`；否则 `Keychain`。
pub fn secret_storage_mode(conn: &rusqlite::Connection) -> Result<SecretStorage, String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM settings WHERE key LIKE ?1",
            rusqlite::params![format!("{BLOB_PREFIX}%")],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(if count > 0 {
        SecretStorage::Blob
    } else {
        SecretStorage::Keychain
    })
}

/// 一次性迁移：把 `tracelink.llm.settings` blob 里的 apiKey / embeddingApiKey 抽到密钥存储，
/// 并从 blob 清除。幂等 —— 迁过之后 blob 里不再有这两个字段，再跑无副作用。
/// keyring 可用则入 keyring，不可用则降级 blob 回退（两种情况都从 LLM blob 清除）。
fn migrate_llm_secrets<B: SecretBackend>(
    backend: &B,
    conn: &rusqlite::Connection,
) -> Result<(), String> {
    let Some(raw) = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            rusqlite::params![LLM_BLOB_KEY],
            |row| row.get::<_, String>(0),
        )
        .ok()
    else {
        return Ok(()); // 尚无 LLM 设置
    };
    let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Ok(()); // 解析失败，不动（不破坏用户数据）
    };
    let Some(obj) = val.as_object_mut() else {
        return Ok(());
    };
    let mut moved = 0usize;
    for field in ["apiKey", "embeddingApiKey"] {
        let has_key = obj
            .get(field)
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        if has_key {
            let key_val = obj.get(field).and_then(|v| v.as_str()).unwrap().to_string();
            let logical = format!("llm.{field}");
            let _ = secret_set(backend, conn, &logical, &key_val);
            obj.remove(field);
            moved += 1;
        }
    }
    if moved > 0 {
        let new_raw = serde_json::to_string(&val).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            rusqlite::params![LLM_BLOB_KEY, new_raw],
        )
        .map_err(|e| e.to_string())?;
        eprintln!("[secret] 迁移 {moved} 个 LLM 密钥出 settings blob（入钥匙串或降级 blob）");
    }
    Ok(())
}

// ============================================================================
// Tauri 命令
// ============================================================================

/// 启动时迁移（生产入口，用 OS 钥匙串后端）。供 `DbState::init` 调用。
pub fn migrate_llm_secrets_default(conn: &rusqlite::Connection) -> Result<(), String> {
    migrate_llm_secrets(&KeyringBackend, conn)
}

/// 生产入口：从 OS 钥匙串读密钥（或降级 blob 回退）。供 Rust 侧 LLM 配置加载等调用。
pub fn secret_get_default(
    conn: &rusqlite::Connection,
    logical: &str,
) -> Result<Option<String>, String> {
    secret_get(&KeyringBackend, conn, logical)
}

/// 生产入口：写密钥到 OS 钥匙串（keyring 不可用时降级 blob）。供 Rust 侧设置保存调用。
pub fn secret_set_default(
    conn: &rusqlite::Connection,
    logical: &str,
    value: &str,
) -> Result<SecretStorage, String> {
    secret_set(&KeyringBackend, conn, logical, value)
}

// ============================================================================
// 测试
// ============================================================================

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/secret.rs → impl）----
pub fn get_secret_impl(db: &crate::db::DbState, key: String) -> Result<Option<String>, String> {
    let state = db;
    let conn = state.lock();
    secret_get(&KeyringBackend, &conn, &key)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/secret.rs → impl）----
pub fn set_secret_impl(
    db: &crate::db::DbState,
    key: String,
    value: String,
) -> Result<SecretStorage, String> {
    let state = db;
    let conn = state.lock();
    secret_set(&KeyringBackend, &conn, &key, &value)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/secret.rs → impl）----
pub fn delete_secret_impl(db: &crate::db::DbState, key: String) -> Result<(), String> {
    let state = db;
    let conn = state.lock();
    secret_delete(&KeyringBackend, &conn, &key)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/secret.rs → impl）----
pub fn secret_storage_mode_cmd_impl(db: &crate::db::DbState) -> Result<SecretStorage, String> {
    let state = db;
    let conn = state.lock();
    secret_storage_mode(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// 内存 mock 后端：`available=false` 模拟 keyring 不可用（触发 blob 降级）。
    /// 让「keyring 可用 / 不可用」两条路径都可确定性测试，不碰真实 OS 钥匙串。
    #[derive(Default)]
    struct MockBackend {
        available: bool,
        store: RefCell<HashMap<String, String>>,
    }

    impl MockBackend {
        fn available() -> Self {
            Self {
                available: true,
                store: Default::default(),
            }
        }
        fn unavailable() -> Self {
            Self {
                available: false,
                store: Default::default(),
            }
        }
    }

    impl SecretBackend for MockBackend {
        fn get(&self, logical: &str) -> Result<Option<String>, String> {
            if !self.available {
                return Err("keyring 不可用".to_string());
            }
            Ok(self.store.borrow().get(logical).cloned())
        }
        fn set(&self, logical: &str, value: &str) -> Result<(), String> {
            if !self.available {
                return Err("keyring 不可用".to_string());
            }
            self.store
                .borrow_mut()
                .insert(logical.to_string(), value.to_string());
            Ok(())
        }
        fn delete(&self, logical: &str) {
            if self.available {
                self.store.borrow_mut().remove(logical);
            }
        }
    }

    /// 建一个带 settings 表的内存库（secret 逻辑只依赖 settings 表）。
    fn setup() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
             );",
        )
        .unwrap();
        conn
    }

    // ---- keyring 可用路径 ----

    #[test]
    fn set_then_get_roundtrip_keychain() {
        let conn = setup();
        let be = MockBackend::available();
        let storage = secret_set(&be, &conn, "llm.apiKey", "sk-test-123").unwrap();
        assert_eq!(storage, SecretStorage::Keychain, "keyring 可用应入钥匙串");
        let got = secret_get(&be, &conn, "llm.apiKey").unwrap();
        assert_eq!(got.as_deref(), Some("sk-test-123"), "写入后应能读回");
        // 存储位置与 secret_set 返回一致（无 blob 回退键 → Keychain）
        assert_eq!(secret_storage_mode(&conn).unwrap(), storage);
    }

    #[test]
    fn get_missing_returns_none() {
        let conn = setup();
        let be = MockBackend::available();
        assert_eq!(secret_get(&be, &conn, "llm.nonexistent").unwrap(), None);
    }

    #[test]
    fn delete_removes_secret() {
        let conn = setup();
        let be = MockBackend::available();
        secret_set(&be, &conn, "llm.apiKey", "sk-x").unwrap();
        secret_delete(&be, &conn, "llm.apiKey").unwrap();
        assert_eq!(
            secret_get(&be, &conn, "llm.apiKey").unwrap(),
            None,
            "删除后应读不到"
        );
    }

    #[test]
    fn set_overwrites_blob_when_keyring_succeeds() {
        // 先降级存 blob（模拟 keyring 曾不可用），再 keyring 可用时重写 → blob 应被清
        let conn = setup();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('tracelink.secrets.llm.apiKey', 'old')",
            [],
        )
        .unwrap();
        let be = MockBackend::available();
        let storage = secret_set(&be, &conn, "llm.apiKey", "new").unwrap();
        assert_eq!(storage, SecretStorage::Keychain);
        assert_eq!(secret_storage_mode(&conn).unwrap(), SecretStorage::Keychain);
        assert_eq!(
            blob_get(&conn, "llm.apiKey").unwrap(),
            None,
            "入 keyring 后 blob 应清空"
        );
    }

    #[test]
    fn migrate_llm_secrets_extracts_keys_from_blob() {
        let conn = setup();
        // 模拟历史 LLM 设置 blob（含 apiKey / embeddingApiKey）
        let blob = serde_json::json!({
            "baseURL": "http://127.0.0.1:11434/v1",
            "apiKey": "sk-legacy",
            "model": "qwen3.5:9b",
            "embeddingApiKey": "emb-legacy"
        });
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('tracelink.llm.settings', ?1)",
            rusqlite::params![blob.to_string()],
        )
        .unwrap();

        let be = MockBackend::available();
        migrate_llm_secrets(&be, &conn).unwrap();

        // 密钥应能从密钥存储读回
        assert_eq!(
            secret_get(&be, &conn, "llm.apiKey").unwrap().as_deref(),
            Some("sk-legacy")
        );
        assert_eq!(
            secret_get(&be, &conn, "llm.embeddingApiKey")
                .unwrap()
                .as_deref(),
            Some("emb-legacy")
        );
        // LLM blob 里应不再含 apiKey / embeddingApiKey，但保留其它字段
        let raw: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'tracelink.llm.settings'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(val.get("apiKey").is_none(), "迁移后 blob 不应再含 apiKey");
        assert!(
            val.get("embeddingApiKey").is_none(),
            "迁移后 blob 不应再含 embeddingApiKey"
        );
        assert_eq!(
            val.get("baseURL").and_then(|v| v.as_str()),
            Some("http://127.0.0.1:11434/v1"),
            "非敏感字段应保留"
        );
    }

    #[test]
    fn migrate_llm_secrets_is_idempotent() {
        let conn = setup();
        let blob = serde_json::json!({ "baseURL": "x", "apiKey": "sk-1", "model": "m" });
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('tracelink.llm.settings', ?1)",
            rusqlite::params![blob.to_string()],
        )
        .unwrap();
        let be = MockBackend::available();
        migrate_llm_secrets(&be, &conn).unwrap();
        // 第二次跑：blob 里已无 apiKey，应无副作用
        migrate_llm_secrets(&be, &conn).unwrap();
        assert_eq!(
            secret_get(&be, &conn, "llm.apiKey").unwrap().as_deref(),
            Some("sk-1"),
            "幂等：二次迁移不破坏已迁密钥"
        );
    }

    #[test]
    fn migrate_noop_when_no_llm_settings() {
        let conn = setup();
        let be = MockBackend::available();
        migrate_llm_secrets(&be, &conn).unwrap(); // 无 LLM 设置 → 无副作用
        assert_eq!(secret_storage_mode(&conn).unwrap(), SecretStorage::Keychain);
    }

    // ---- keyring 不可用路径（降级 blob，用户裁定的回退策略）----

    #[test]
    fn set_falls_back_to_blob_when_keyring_unavailable() {
        let conn = setup();
        let be = MockBackend::unavailable();
        let storage = secret_set(&be, &conn, "llm.apiKey", "sk-plain").unwrap();
        assert_eq!(storage, SecretStorage::Blob, "keyring 不可用应降级 blob");
        // 应能从 blob 读回
        assert_eq!(
            secret_get(&be, &conn, "llm.apiKey").unwrap().as_deref(),
            Some("sk-plain")
        );
        // 存储模式如实报 Blob（明文）
        assert_eq!(secret_storage_mode(&conn).unwrap(), SecretStorage::Blob);
    }

    #[test]
    fn storage_mode_reflects_blob_fallback() {
        let conn = setup();
        // 无 blob 回退键时：报 Keychain（无密钥降级明文）
        assert_eq!(secret_storage_mode(&conn).unwrap(), SecretStorage::Keychain);
        // 手动放一个 blob 回退键 → 应报 Blob（明文）
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('tracelink.secrets.llm.apiKey', 'plain')",
            [],
        )
        .unwrap();
        assert_eq!(
            secret_storage_mode(&conn).unwrap(),
            SecretStorage::Blob,
            "blob 存在明文密钥时应报 Blob"
        );
    }

    /// flaky 后端：写「成功」但读回 None（模拟无头 / 测试环境 keychain 写成功读不到）。
    /// 用于锁定「读回失败必须保留 blob 备份、绝不丢密钥」这条健壮性保证。
    struct FlakyBackend;
    impl SecretBackend for FlakyBackend {
        fn get(&self, _logical: &str) -> Result<Option<String>, String> {
            Ok(None) // 写成功但读不到
        }
        fn set(&self, _logical: &str, _value: &str) -> Result<(), String> {
            Ok(()) // 写「成功」
        }
        fn delete(&self, _logical: &str) {}
    }

    #[test]
    fn flaky_keyring_keeps_blob_backup_not_lose_secret() {
        let conn = setup();
        let be = FlakyBackend;
        // 写「成功」但读回 None → 必须保留 blob 备份（降级 Blob），密钥不丢
        let storage = secret_set(&be, &conn, "llm.apiKey", "sk-critical").unwrap();
        assert_eq!(storage, SecretStorage::Blob, "读回失败应降级 Blob 保留备份");
        // 密钥仍能从 blob 读回（不丢）
        assert_eq!(
            secret_get(&be, &conn, "llm.apiKey").unwrap().as_deref(),
            Some("sk-critical"),
            "flaky keyring 下密钥必须可从 blob 读回"
        );
        assert_eq!(secret_storage_mode(&conn).unwrap(), SecretStorage::Blob);
    }

    #[test]
    fn migrate_falls_back_to_blob_when_keyring_unavailable() {
        let conn = setup();
        let blob = serde_json::json!({ "baseURL": "x", "apiKey": "sk-legacy", "model": "m" });
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('tracelink.llm.settings', ?1)",
            rusqlite::params![blob.to_string()],
        )
        .unwrap();
        let be = MockBackend::unavailable();
        migrate_llm_secrets(&be, &conn).unwrap();
        // keyring 不可用：密钥降级 blob 回退，仍能从密钥存储读回
        assert_eq!(
            secret_get(&be, &conn, "llm.apiKey").unwrap().as_deref(),
            Some("sk-legacy")
        );
        assert_eq!(
            secret_storage_mode(&conn).unwrap(),
            SecretStorage::Blob,
            "应如实报明文"
        );
        // LLM blob 里应已清除 apiKey
        let raw: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'tracelink.llm.settings'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(
            val.get("apiKey").is_none(),
            "降级路径也应从 LLM blob 清除 apiKey"
        );
    }
}
