// ============================================================================/
// db/domains.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::domains::create_domain_impl;
use trace_core::db::domains::Domain;
use trace_core::db::domains::DomainSuggestion;
use trace_core::db::domains::StandardDomain;
use trace_core::db::DbState;
#[tauri::command]
pub fn list_domains(state: State<DbState>) -> Result<Vec<Domain>, String> {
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

#[tauri::command]
pub fn create_domain(
    state: State<DbState>,
    id: String,
    name: String,
    description: Option<String>,
) -> Result<(), String> {
    let conn = state.lock();
    create_domain_impl(&conn, &id, &name, description.as_deref())
}

#[tauri::command]
pub fn delete_domain(state: State<DbState>, id: String) -> Result<(), String> {
    let conn = state.lock();
    // 清理报告行业引用（FK 为 ON DELETE SET NULL，显式清理更稳妥）
    let _ = conn
        .execute("UPDATE reports SET domain_id = NULL WHERE domain_id = ?1", rusqlite::params![id]);
    conn.execute("DELETE FROM domains WHERE id = ?1", rusqlite::params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn assign_domain(
    state: State<DbState>,
    standard_id: String,
    domain_id: String,
) -> Result<(), String> {
    let conn = state.lock();
    conn.execute(
        "INSERT OR IGNORE INTO standard_domains (standard_id, domain_id) VALUES (?1, ?2)",
        rusqlite::params![standard_id, domain_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn unbind_domain(
    state: State<DbState>,
    standard_id: String,
    domain_id: String,
) -> Result<(), String> {
    let conn = state.lock();
    conn.execute(
        "DELETE FROM standard_domains WHERE standard_id = ?1 AND domain_id = ?2",
        rusqlite::params![standard_id, domain_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn save_domain_suggestion(
    state: State<DbState>,
    id: String,
    standard_id: String,
    suggested_domain: String,
    confidence: Option<f64>,
    reasoning: Option<String>,
) -> Result<(), String> {
    let conn = state.lock();
    conn.execute(
        "INSERT OR REPLACE INTO domain_suggestions (id, standard_id, suggested_domain, confidence, reasoning, status)
         VALUES (?1, ?2, ?3, ?4, ?5, 'pending')",
        rusqlite::params![id, standard_id, suggested_domain, confidence, reasoning],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn resolve_domain_suggestion(
    state: State<DbState>,
    suggestion_id: String,
    accepted: bool,
    domain_id: Option<String>,
) -> Result<(), String> {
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

#[tauri::command]
pub fn list_standard_domains(state: State<DbState>) -> Result<Vec<StandardDomain>, String> {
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

#[tauri::command]
pub fn list_pending_suggestions(state: State<DbState>) -> Result<Vec<DomainSuggestion>, String> {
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
