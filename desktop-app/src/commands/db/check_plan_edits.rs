// ============================================================================/
// db/check_plan_edits.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::{json, Value};
use tauri::State;
use trace_core::alignment::check_plan_edits::EDITS_NS;
use trace_core::db::audit::{self, AuditEvent};
use trace_core::db::DbState;

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn save_checkpoint_edit(
    db: State<DbState>,
    standard_no: String,
    clause_id: String,
    check_id: String,
    limit_text: Option<String>,
    spec: Option<Value>,
    check_type: Option<String>,
    certified_by: Option<String>,
) -> Result<Value, String> {
    if standard_no.trim().is_empty() || clause_id.trim().is_empty() || check_id.trim().is_empty() {
        return Err("标准号 / 条款号 / 检查点编号不能为空".into());
    }
    let mut values = json!({
        "clause_id": clause_id,
        "check_id": check_id,
        "certified": true,
        "certified_at": chrono::Utc::now().to_rfc3339(),
    });
    let mut fields = 0usize;
    if let Some(t) = limit_text.filter(|s| !s.trim().is_empty()) {
        values["limit_text"] = json!(t);
        fields += 1;
    }
    if let Some(s) = spec.filter(|v| !v.is_null()) {
        values["spec"] = s;
        fields += 1;
    }
    if let Some(t) = check_type.filter(|s| !s.trim().is_empty()) {
        values["check_type"] = json!(t);
        fields += 1;
    }
    if fields == 0 {
        return Err("修正内容不能全空（limit_text / spec / check_type 至少一项）".into());
    }
    let actor = certified_by.filter(|s| !s.trim().is_empty());
    if let Some(obj) = values.as_object_mut() {
        if let Some(by) = actor.as_deref() {
            obj.insert("certified_by".into(), json!(by));
        }
    }

    let mut conn = db.lock();
    let checkpoint_id = format!("{clause_id}#{check_id}");
    let entity_id = format!("{standard_no}#{checkpoint_id}");
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, parent_id, \"values\", pending_writes, metadata)
         VALUES (?1, ?2, ?3, NULL, ?4, NULL, NULL)",
        rusqlite::params![standard_no, EDITS_NS, checkpoint_id, values.to_string()],
    )
    .map_err(|e| e.to_string())?;
    audit::record(
        &tx,
        &AuditEvent {
            actor,
            action: "checkpoint_certified".into(),
            entity: "check_plan_edits".into(),
            entity_id,
            detail: json!({ "standard_no": standard_no, "clause_id": clause_id, "check_id": check_id }),
        },
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(values)
}

#[tauri::command]
pub fn list_checkpoint_edits(
    db: State<DbState>,
    standard_no: String,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    let mut stmt = conn
        .prepare(
            "SELECT checkpoint_id, created_at, \"values\" FROM checkpoints
             WHERE checkpoint_ns = ?1 AND thread_id = ?2 ORDER BY checkpoint_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![EDITS_NS, standard_no], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        let Ok(mut v) = serde_json::from_str::<Value>(&row.2) else { continue };
        if let Some(obj) = v.as_object_mut() {
            obj.insert("checkpointId".into(), json!(row.0));
            obj.insert("createdAt".into(), json!(row.1));
        }
        out.push(v);
    }
    Ok(out)
}
