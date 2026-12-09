pub mod audit;
pub mod backup;
pub mod check_plan_edits;
pub mod checkpoints;
pub mod determinism;
pub mod domains;
pub mod eval;
pub mod files;
pub mod migrations;
pub mod ontology;
pub mod parse_artifacts;
pub mod reports;
pub mod scale;
pub mod schema;
pub mod scope_diff;
pub mod secret;
pub mod sessions;
pub mod settings;
pub mod snapshot;
pub mod standards;
pub mod timestamp;
pub mod vectors;

use std::path::Path;
use std::sync::{Arc, Mutex};

/// 全局数据库连接（Arc<Mutex> 保护，Tauri command 线程安全 + worker 可克隆注入）
#[derive(Clone)]
pub struct DbState {
    pub conn: Arc<Mutex<rusqlite::Connection>>,
}

/// 从 `{ path, exists }` 形态的解析结果中取值（exists=false 时无需放行）。
/// 资产协议放行本身在 desktop-app（Tauri 专属），这里只做取值判定。
pub fn asset_path_from_info(info: &serde_json::Value) -> Option<String> {
    if info.get("exists").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    info.get("path").and_then(|v| v.as_str()).map(String::from)
}

impl DbState {
    /// 初始化数据库；失败时返回带用户可读信息的错误（由 setup 传播为启动失败提示，
    /// 而非 panic 崩溃）
    pub fn init(app_data_dir: Option<&Path>) -> Result<Self, String> {
        // 专属项目文件夹（`~/.TraceLink`，`TRACELINK_HOME` 可覆盖）：不存在则创建布局；
        // 旧 app_data_dir 里已有库时做一次性快照迁移（旧文件保留不删）
        let home = crate::paths::resolve(app_data_dir)?;
        let db_path = crate::paths::db_path(&home.root);
        let mut conn = rusqlite::Connection::open(&db_path)
            .map_err(|e| format!("无法打开数据库 {:?}: {e}", db_path))?;

        // 启用 WAL 模式 + 外键约束
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;",
        )
        .map_err(|e| format!("PRAGMA 设置失败: {e}"))?;

        // 执行 schema 迁移（带版本号管理）
        schema::migrate(&conn).map_err(|e| format!("数据库 schema 迁移失败: {e}"))?;

        // v18: 回填已有标准的章节统计（clause_count/testable_count/seq）
        crate::import::chapter_onto::backfill_chapter_stats(&mut conn)
            .map_err(|e| format!("章节统计回填失败: {e}"))?;

        // v22: 回填已有条款/章节的角色标注（clause_role/chapter_role）
        crate::import::chapter_onto::backfill_clause_roles(&mut conn)
            .map_err(|e| format!("角色标注回填失败: {e}"))?;

        // WP-32: 把历史 LLM 设置 blob 里的 API key 迁出到 OS 钥匙串（或降级 blob 回退），幂等
        secret::migrate_llm_secrets_default(&conn).map_err(|e| format!("密钥迁移失败: {e}"))?;

        eprintln!("[TraceLink] 数据库已初始化: {:?}", db_path);

        Ok(DbState {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// 获取连接引用（command 内部使用）
    pub fn lock(&self) -> std::sync::MutexGuard<'_, rusqlite::Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
}
