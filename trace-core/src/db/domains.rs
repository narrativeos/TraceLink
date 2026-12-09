// ============================================================================
// Domains: 领域管理 + 领域建议
// ============================================================================
use serde::Serialize;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Domain {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub created_at: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DomainSuggestion {
    pub id: String,
    pub standard_id: String,
    pub suggested_domain: String,
    pub confidence: Option<f64>,
    pub reasoning: Option<String>,
    pub status: String,
    pub created_at: String,
}

/// 创建/更新领域（真 upsert；独立可测）。
/// ⚠️ 不能用 INSERT OR REPLACE：其「先删后插」会触发 reports/standards.domain_id
/// 的 ON DELETE SET NULL，把已归属该域的全部报告/标准置空。
pub fn create_domain_impl(
    conn: &rusqlite::Connection,
    id: &str,
    name: &str,
    description: Option<&str>,
) -> Result<(), String> {
    let exists: bool = conn
        .query_row("SELECT 1 FROM domains WHERE id=?1", [id], |_| Ok(()))
        .is_ok();
    if exists {
        conn.execute(
            "UPDATE domains SET name=?2, description=?3 WHERE id=?1",
            rusqlite::params![id, name, description],
        )
    } else {
        conn.execute(
            "INSERT INTO domains (id, name, description) VALUES (?1, ?2, ?3)",
            rusqlite::params![id, name, description],
        )
    }
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 绑定领域到标准（追加语义：一个标准可绑定多个领域，幂等）
/// 领域是相对抽象的分类概念（行业只是其中一种，如 电力/出版），与本体正交
/// 解除标准与领域的绑定
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StandardDomain {
    pub standard_id: String,
    pub domain_id: String,
    pub domain_name: String,
}

/// 标准 → 领域绑定映射（多对多：一个标准可有多行，仅返回已绑定的）
/// 领域映射（对齐流水线 conn 版）：{byStd: {stdId: [domainId]}, byId: {domainId: name}}
/// 与前端 loadDomainMaps 一致；失败返回空映射（降级为非领域门控）。
pub fn load_domain_maps_conn(conn: &rusqlite::Connection) -> Result<serde_json::Value, String> {
    use serde_json::{json, Map, Value};
    let mut by_std: Map<String, Value> = Map::new();
    {
        let mut stmt = conn
            .prepare("SELECT sd.standard_id, d.id FROM standard_domains sd JOIN domains d ON sd.domain_id = d.id ORDER BY sd.bound_at")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for r in rows {
            let (std_id, dom_id) = r.map_err(|e| e.to_string())?;
            if let Some(arr) = by_std.get_mut(&std_id).and_then(|v| v.as_array_mut()) {
                arr.push(json!(dom_id));
            } else {
                by_std.insert(std_id, json!([dom_id]));
            }
        }
    }
    let mut by_id: Map<String, Value> = Map::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, name FROM domains ORDER BY name")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for r in rows {
            let (id, name) = r.map_err(|e| e.to_string())?;
            by_id.insert(id, json!(name));
        }
    }
    Ok(json!({ "byStd": by_std, "byId": by_id }))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn list_domains_impl(db: &crate::db::DbState) -> Result<Vec<Domain>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare("SELECT id, name, description, created_at FROM domains ORDER BY name")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(Domain {
                id: row.get(0)?,
                name: row.get(1)?,
                description: row.get(2)?,
                created_at: row.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn delete_domain_impl(db: &crate::db::DbState, id: String) -> Result<(), String> {
    let state = db;
    let conn = state.lock();
    // 清理报告行业引用（FK 为 ON DELETE SET NULL，显式清理更稳妥）
    let _ = conn.execute(
        "UPDATE reports SET domain_id = NULL WHERE domain_id = ?1",
        rusqlite::params![id],
    );
    conn.execute("DELETE FROM domains WHERE id = ?1", rusqlite::params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn assign_domain_impl(
    db: &crate::db::DbState,
    standard_id: String,
    domain_id: String,
) -> Result<(), String> {
    let state = db;
    let conn = state.lock();
    conn.execute(
        "INSERT OR IGNORE INTO standard_domains (standard_id, domain_id) VALUES (?1, ?2)",
        rusqlite::params![standard_id, domain_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn unbind_domain_impl(
    db: &crate::db::DbState,
    standard_id: String,
    domain_id: String,
) -> Result<(), String> {
    let state = db;
    let conn = state.lock();
    conn.execute(
        "DELETE FROM standard_domains WHERE standard_id = ?1 AND domain_id = ?2",
        rusqlite::params![standard_id, domain_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn save_domain_suggestion_impl(
    db: &crate::db::DbState,
    id: String,
    standard_id: String,
    suggested_domain: String,
    confidence: Option<f64>,
    reasoning: Option<String>,
) -> Result<(), String> {
    let state = db;
    let conn = state.lock();
    conn.execute(
        "INSERT OR REPLACE INTO domain_suggestions (id, standard_id, suggested_domain, confidence, reasoning, status)
         VALUES (?1, ?2, ?3, ?4, ?5, 'pending')",
        rusqlite::params![id, standard_id, suggested_domain, confidence, reasoning],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn resolve_domain_suggestion_impl(
    db: &crate::db::DbState,
    suggestion_id: String,
    accepted: bool,
    domain_id: Option<String>,
) -> Result<(), String> {
    let state = db;
    let conn = state.lock();
    let status = if accepted { "accepted" } else { "rejected" };
    conn.execute(
        "UPDATE domain_suggestions SET status = ?1 WHERE id = ?2",
        rusqlite::params![status, suggestion_id],
    )
    .map_err(|e| e.to_string())?;

    // 接受时：将领域绑定到标准（多对多绑定表）
    if accepted {
        let std_id: String = conn
            .query_row(
                "SELECT standard_id FROM domain_suggestions WHERE id = ?1",
                rusqlite::params![suggestion_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if let Some(did) = domain_id {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO standard_domains (standard_id, domain_id) VALUES (?1, ?2)",
                rusqlite::params![std_id, did],
            );
        }
    }
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn list_standard_domains_impl(db: &crate::db::DbState) -> Result<Vec<StandardDomain>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare("SELECT sd.standard_id, d.id, d.name FROM standard_domains sd JOIN domains d ON sd.domain_id = d.id ORDER BY sd.bound_at")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(StandardDomain {
                standard_id: row.get(0)?,
                domain_id: row.get(1)?,
                domain_name: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/domains.rs → impl）----
pub fn list_pending_suggestions_impl(
    db: &crate::db::DbState,
) -> Result<Vec<DomainSuggestion>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare("SELECT id, standard_id, suggested_domain, confidence, reasoning, status, created_at FROM domain_suggestions WHERE status = 'pending' ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(DomainSuggestion {
                id: row.get(0)?,
                standard_id: row.get(1)?,
                suggested_domain: row.get(2)?,
                confidence: row.get(3)?,
                reasoning: row.get(4)?,
                status: row.get(5)?,
                created_at: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::db::schema::migrate;

    /// v11 迁移：种子领域（电力/出版，行业类领域）+ 报告领域列
    #[test]
    fn test_v11_seeds_domains() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        let names: Vec<String> = conn
            .prepare("SELECT name FROM domains ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        assert!(names.contains(&"电力".to_string()));
        assert!(names.contains(&"出版".to_string()));
    }

    /// delete_domain：清理报告的行业引用
    #[test]
    fn test_delete_domain_clears_report_reference() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, domain_id) VALUES ('r1','R1','d-power')",
            [],
        )
        .unwrap();

        // 直接执行 delete_domain 的清理逻辑（command 需 State，这里验证 SQL 行为）
        conn.execute(
            "UPDATE reports SET domain_id = NULL WHERE domain_id = 'd-power'",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM domains WHERE id = 'd-power'", [])
            .unwrap();

        let r: Option<String> = conn
            .query_row(
                "SELECT domain_id FROM reports WHERE report_id='r1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(r.is_none());
    }

    /// create_domain：同 id 重建领域不得把已归属报告的 domain_id 置空（旧 REPLACE 会 SET NULL）
    #[test]
    fn test_create_domain_upsert_keeps_report_domain() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        super::create_domain_impl(&conn, "d1", "电力", None).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, domain_id) VALUES ('r1','R1','d1')",
            [],
        )
        .unwrap();
        // 同 id 重建（更新名称/描述）
        super::create_domain_impl(&conn, "d1", "电网", Some("desc")).unwrap();
        // 报告领域归属保留（旧 REPLACE 会置 NULL）
        let d: Option<String> = conn
            .query_row(
                "SELECT domain_id FROM reports WHERE report_id='r1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(d.as_deref(), Some("d1"), "reports.domain_id 不得被置空");
        // 领域字段已更新
        let (name, desc): (String, Option<String>) = conn
            .query_row(
                "SELECT name, description FROM domains WHERE id='d1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(name, "电网");
        assert_eq!(desc.as_deref(), Some("desc"));
    }
}
