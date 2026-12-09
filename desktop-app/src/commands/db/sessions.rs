// ============================================================================/
// db/sessions.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::audit;
use trace_core::db::sessions::add_mapping_impl;
use trace_core::db::sessions::change_mapping_impl;
use trace_core::db::sessions::data_health_impl;
use trace_core::db::sessions::delete_session_impl;
use trace_core::db::sessions::get_session_full_impl;
use trace_core::db::sessions::latest_signature_impl;
use trace_core::db::sessions::record_llm_attribution;
use trace_core::db::sessions::remove_mapping_impl;
use trace_core::db::sessions::restore_session_impl;
use trace_core::db::sessions::save_matrix_impl;
use trace_core::db::sessions::save_unmatched_impl;
use trace_core::db::sessions::sign_session_impl;
use trace_core::db::sessions::update_mapping_review_with_matrix_impl;
use trace_core::db::sessions::DataHealth;
use trace_core::db::snapshot;
use trace_core::db::DbState;
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn save_session(
    db: State<DbState>,
    alignment_id: String,
    report_id: String,
    engine_version: Option<String>,
    status: Option<String>,
    operator: Option<String>,
    summary: Option<serde_json::Value>,
    standard_ids: Vec<String>,
) -> Result<String, String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let conn: &rusqlite::Connection = &tx;
    // 兼容前端传 report_no 的情况：若按 report_id 查不到但匹配某报告的 report_no，解析为真实 report_id
    // （TraceView 导入的报告 report_id 为 RPT- 派生 ID，与 report_no 不同）
    let report_id = conn
        .query_row(
            "SELECT report_id FROM reports WHERE report_id = ?1 OR report_no = ?1 LIMIT 1",
            rusqlite::params![report_id],
            |r| r.get::<_, String>(0),
        )
        .map_err(|_| {
            format!("报告不存在，无法创建对齐会话（report_id/report_no={}）", report_id)
        })?;
    // 真 upsert：INSERT OR REPLACE 的「先删后插」会触发 mappings/check_results/
    // evidence_chains 的 ON DELETE CASCADE，静默清空已存在会话的全部对齐数据
    let exists: bool = conn
        .query_row("SELECT 1 FROM sessions WHERE alignment_id=?1", [alignment_id.as_str()], |_| {
            Ok(())
        })
        .is_ok();
    let params = rusqlite::params![
        alignment_id,
        report_id,
        engine_version,
        status.unwrap_or_else(|| "running".into()),
        operator,
        summary.and_then(|v| serde_json::to_string(&v).ok()),
    ];
    if exists {
        conn.execute(
            "UPDATE sessions SET report_id=?2, engine_version=?3, status=?4, operator=?5, summary=?6 WHERE alignment_id=?1",
            params,
        )
    } else {
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, engine_version, status, operator, summary)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params,
        )
    }
    .map_err(|e| e.to_string())?;
    // WP-05：会话首次落库即记归因（只补空，不覆盖既有值）
    record_llm_attribution(conn, &alignment_id)?;
    conn.execute(
        "DELETE FROM session_standards WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    for sid in &standard_ids {
        conn.execute(
            "INSERT OR IGNORE INTO session_standards (alignment_id, standard_id) VALUES (?1, ?2)",
            rusqlite::params![alignment_id, sid],
        )
        .map_err(|e| e.to_string())?;
    }
    // WP-38：与上面的业务写入同事务留痕（detail 只放规模与迁移，不放正文）
    audit::record_for_session(
        conn,
        &alignment_id,
        "session_save",
        serde_json::json!({ "creates": !exists, "standard_count": standard_ids.len() }),
    )?;
    // WP-39：结论快照与业务写入同事务（直接改结论表可被 verify_integrity 检出）
    snapshot::record_snapshot(conn, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(alignment_id)
}

#[tauri::command]
pub fn save_mappings(
    db: State<DbState>,
    alignment_id: String,
    mappings: Vec<serde_json::Value>,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let conn: &rusqlite::Connection = &tx;
    conn.execute("DELETE FROM mappings WHERE alignment_id = ?1", rusqlite::params![alignment_id])
        .map_err(|e| e.to_string())?;
    for m in &mappings {
        let std_ref = &m["standard_ref"];
        let rpt_ref = &m["report_ref"];
        conn.execute(
            "INSERT OR REPLACE INTO mappings (alignment_id, standard_id, clause_id, item_id, match_type, similarity_score, confidence, match_evidence, review_status, reviewer, reviewed_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            rusqlite::params![
                alignment_id,
                std_ref["standard_id"].as_str().unwrap_or(""),
                std_ref["clause_id"].as_str().unwrap_or(""),
                rpt_ref["item_id"].as_str().unwrap_or(""),
                m.get("match_type").and_then(|v| v.as_str()),
                m.get("similarity_score").and_then(|v| v.as_f64()),
                m.get("confidence").and_then(|v| v.as_str()),
                m.get("match_evidence").and_then(|v| serde_json::to_string(v).ok()),
                m.get("review").and_then(|r| r.get("status")).and_then(|v| v.as_str()).unwrap_or("pending"),
                m.get("review").and_then(|r| r.get("reviewer")).and_then(|v| v.as_str()),
                m.get("review").and_then(|r| r.get("reviewed_at")).and_then(|v| v.as_str()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    audit::record_for_session(
        conn,
        &alignment_id,
        "mappings_save",
        serde_json::json!({ "count": mappings.len() }),
    )?;
    // WP-39：结论快照与业务写入同事务
    snapshot::record_snapshot(conn, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn update_mapping_review(
    db: State<DbState>,
    alignment_id: String,
    standard_id: String,
    clause_id: String,
    item_id: String,
    status: String,
    reviewer: Option<String>,
    note: Option<String>,
) -> Result<serde_json::Value, String> {
    // WP-38：复核结论是人工改动，改动与审计必须同事务（原则 3）
    // WP-09d：重算出的矩阵与复核改动同事务落库 —— 结论和它的依据不能分两次提交
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let result = update_mapping_review_with_matrix_impl(
        &tx,
        &alignment_id,
        &standard_id,
        &clause_id,
        &item_id,
        &status,
        reviewer.as_deref(),
        note.as_deref(),
    )?;
    // WP-39：复核 + 重算矩阵后取快照（与业务写入同事务）
    snapshot::record_snapshot(&tx, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(result)
}

#[tauri::command]
pub fn add_mapping(
    db: State<DbState>,
    alignment_id: String,
    standard_id: String,
    clause_id: String,
    item_id: String,
    reviewer: Option<String>,
    note: Option<String>,
) -> Result<serde_json::Value, String> {
    // 人工补充映射是人工改动：改动 + 审计 + 重算矩阵 + 快照同事务（原则 3 / WP-38 / WP-39）
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let result = add_mapping_impl(
        &tx,
        &alignment_id,
        &standard_id,
        &clause_id,
        &item_id,
        reviewer.as_deref(),
        note.as_deref(),
    )?;
    snapshot::record_snapshot(&tx, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(result)
}

#[tauri::command]
pub fn remove_mapping(
    db: State<DbState>,
    alignment_id: String,
    standard_id: String,
    clause_id: String,
    item_id: String,
    reviewer: Option<String>,
    note: Option<String>,
) -> Result<serde_json::Value, String> {
    // 人工移除映射是人工改动：改动 + 审计 + 重算矩阵 + 快照同事务（原则 3 / WP-38 / WP-39）
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let result = remove_mapping_impl(
        &tx,
        &alignment_id,
        &standard_id,
        &clause_id,
        &item_id,
        reviewer.as_deref(),
        note.as_deref(),
    )?;
    snapshot::record_snapshot(&tx, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(result)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn change_mapping(
    db: State<DbState>,
    alignment_id: String,
    standard_id: String,
    clause_id: String,
    old_item_id: String,
    new_item_id: String,
    reviewer: Option<String>,
    note: Option<String>,
) -> Result<serde_json::Value, String> {
    // 人工改配对是人工改动：改动 + 审计 + 重算矩阵 + 快照同事务（原则 3 / WP-38 / WP-39）
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let result = change_mapping_impl(
        &tx,
        &alignment_id,
        &standard_id,
        &clause_id,
        &old_item_id,
        &new_item_id,
        reviewer.as_deref(),
        note.as_deref(),
    )?;
    snapshot::record_snapshot(&tx, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(result)
}

#[tauri::command]
pub fn save_unmatched(
    db: State<DbState>,
    alignment_id: String,
    unmatched: serde_json::Value,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    save_unmatched_impl(&tx, &alignment_id, unmatched)?;
    // WP-39：结论快照与业务写入同事务
    snapshot::record_snapshot(&tx, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))
}

#[tauri::command]
pub fn save_check_results(
    db: State<DbState>,
    alignment_id: String,
    checks: Vec<serde_json::Value>,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let conn: &rusqlite::Connection = &tx;
    conn.execute(
        "DELETE FROM check_results WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    for c in &checks {
        conn.execute(
            "INSERT OR REPLACE INTO check_results (alignment_id, mapping_key, check_type, result, borderline, numeric_warning, measured, \"limit\", note, standard_ref, report_ref)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            rusqlite::params![
                alignment_id,
                c.get("mapping_key").and_then(|v| v.as_str()),
                c["check_type"].as_str().unwrap_or(""),
                c["result"].as_str().unwrap_or(""),
                c.get("borderline").and_then(|v| v.as_bool()).unwrap_or(false) as i32,
                c.get("numeric_warning").and_then(|v| v.as_bool()).unwrap_or(false) as i32,
                c.get("measured").and_then(|v| serde_json::to_string(v).ok()),
                c.get("limit").and_then(|v| v.as_str()),
                c.get("note").and_then(|v| v.as_str()),
                c.get("standard_ref").and_then(|v| v.as_str()),
                c.get("report_ref").and_then(|v| v.as_str()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    audit::record_for_session(
        conn,
        &alignment_id,
        "check_results_save",
        serde_json::json!({ "count": checks.len() }),
    )?;
    // WP-39：结论快照与业务写入同事务
    snapshot::record_snapshot(conn, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn save_matrix(
    db: State<DbState>,
    alignment_id: String,
    rows: Vec<serde_json::Value>,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let conn: &rusqlite::Connection = &tx;
    save_matrix_impl(conn, &alignment_id, &rows)?;
    // WP-39：结论快照与业务写入同事务
    snapshot::record_snapshot(conn, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn save_evidence_chains(
    db: State<DbState>,
    alignment_id: String,
    chains: Vec<serde_json::Value>,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let conn: &rusqlite::Connection = &tx;
    conn.execute(
        "DELETE FROM evidence_chains WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    for c in &chains {
        conn.execute(
            "INSERT OR REPLACE INTO evidence_chains (alignment_id, ev_id, clause, report_item, finding, standard_location, report_location)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![
                alignment_id,
                c["id"].as_str().unwrap_or(""),
                c.get("clause").and_then(|v| v.as_str()),
                c.get("report_item").and_then(|v| v.as_str()),
                c.get("finding").and_then(|v| v.as_str()),
                c.get("standard_location").and_then(|v| serde_json::to_string(v).ok()),
                c.get("report_location").and_then(|v| serde_json::to_string(v).ok()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    audit::record_for_session(
        conn,
        &alignment_id,
        "evidence_save",
        serde_json::json!({ "count": chains.len() }),
    )?;
    // WP-39：结论快照与业务写入同事务
    snapshot::record_snapshot(conn, &alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn list_sessions(db: State<DbState>) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    let mut stmt = conn
        .prepare("SELECT s.alignment_id, s.report_id, r.report_no, s.status, s.created_at, s.engine_version, s.llm_endpoint_class, (SELECT COUNT(*) FROM session_standards ss WHERE ss.alignment_id = s.alignment_id) FROM sessions s LEFT JOIN reports r ON s.report_id = r.report_id WHERE s.deleted_at IS NULL ORDER BY s.created_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(serde_json::json!({
                "alignment_id": row.get::<_, String>(0)?,
                "report_id": row.get::<_, String>(1)?,
                "report_no": row.get::<_, Option<String>>(2)?,
                "status": row.get::<_, Option<String>>(3)?,
                "created_at": row.get::<_, String>(4)?,
                "engine_version": row.get::<_, Option<String>>(5)?,
                // WP-04 遗留的 per-record 远端角标：归因来自记录本身，不用当前设置冒充历史
                "llm_endpoint_class": row.get::<_, Option<String>>(6)?,
                "standard_count": row.get::<_, i64>(7)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_data_health(db: State<DbState>) -> Result<DataHealth, String> {
    let conn = db.lock();
    data_health_impl(&conn)
}

#[tauri::command]
pub fn update_session_status(
    db: State<DbState>,
    alignment_id: String,
    status: String,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    tx.execute(
        "UPDATE sessions SET status = ?1 WHERE alignment_id = ?2",
        rusqlite::params![status, alignment_id],
    )
    .map_err(|e| e.to_string())?;
    audit::record_for_session(
        &tx,
        &alignment_id,
        "session_status",
        serde_json::json!({ "status": status }),
    )?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn get_session_full(
    db: State<DbState>,
    alignment_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock();
    get_session_full_impl(&conn, &alignment_id)
}

#[tauri::command]
pub fn sign_session_cmd(
    db: State<DbState>,
    alignment_id: String,
    signer: Option<String>,
) -> Result<serde_json::Value, String> {
    let guard = db.lock();
    let tx = guard.unchecked_transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    let out = sign_session_impl(&tx, &alignment_id, signer.as_deref())?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(out)
}

#[tauri::command]
pub fn latest_session_signature(
    db: State<DbState>,
    alignment_id: String,
) -> Result<serde_json::Value, String> {
    let conn = db.lock();
    Ok(latest_signature_impl(&conn, &alignment_id))
}

#[tauri::command]
pub fn delete_session(db: State<DbState>, alignment_id: String) -> Result<(), String> {
    let guard = db.lock();
    delete_session_impl(&guard, &alignment_id)
}

#[tauri::command]
pub fn restore_session(db: State<DbState>, alignment_id: String) -> Result<(), String> {
    let guard = db.lock();
    restore_session_impl(&guard, &alignment_id)
}
