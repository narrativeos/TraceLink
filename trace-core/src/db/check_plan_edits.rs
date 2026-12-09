// ============================================================================
use crate::alignment::check_plan_edits::EDITS_NS;
use crate::db::audit::{self, AuditEvent};
use serde_json::{json, Value};
// 检查点认证修正：命令层（CHECKPOINT_PANEL_DESIGN 切片 4）
// ----------------------------------------------------------------------------
// save_checkpoint_edit：把人工修正写入 checkpoints 表
//   （thread_id=标准号，checkpoint_ns="check_plan_edits"，
//     checkpoint_id="{clause_id}#{check_id}"，免迁移），并埋 audit_log
//   （checkpoint_certified）。业务写入与审计行**同一事务**（WP-38 红线）。
// list_checkpoint_edits：供检查点面板展示「已认证」标记与修正内容。
// 实例化叠加语义见 alignment/check_plan_edits.rs。
// ============================================================================

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/check_plan_edits.rs → impl）----
#[allow(clippy::too_many_arguments)]
pub fn save_checkpoint_edit_impl(
    db: &crate::db::DbState,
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

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/check_plan_edits.rs → impl）----
pub fn list_checkpoint_edits_impl(
    db: &crate::db::DbState,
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
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        let Ok(mut v) = serde_json::from_str::<Value>(&row.2) else {
            continue;
        };
        if let Some(obj) = v.as_object_mut() {
            obj.insert("checkpointId".into(), json!(row.0));
            obj.insert("createdAt".into(), json!(row.1));
        }
        out.push(v);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::alignment::check_plan_edits::EDITS_NS;
    use crate::db::audit::{self, AuditEvent};
    use serde_json::{json, Value};

    fn setup() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE checkpoints (
                thread_id TEXT NOT NULL,
                checkpoint_ns TEXT NOT NULL DEFAULT '',
                checkpoint_id TEXT NOT NULL,
                parent_id TEXT,
                \"values\" TEXT NOT NULL,
                pending_writes TEXT,
                metadata TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id)
            );
            CREATE TABLE audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts TEXT NOT NULL,
                actor TEXT,
                action TEXT NOT NULL,
                entity TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                detail TEXT NOT NULL,
                prev_hash TEXT NOT NULL,
                row_hash TEXT NOT NULL
            );",
        )
        .unwrap();
        conn
    }

    /// 命令体的镜像逻辑（不经过 State）：写入 + 审计必须同连接可见
    fn save_impl(
        conn: &mut rusqlite::Connection,
        standard_no: &str,
        clause_id: &str,
        check_id: &str,
        values: &Value,
        actor: Option<String>,
    ) -> Result<(), String> {
        let checkpoint_id = format!("{clause_id}#{check_id}");
        let entity_id = format!("{standard_no}#{checkpoint_id}");
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR REPLACE INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, \"values\") VALUES (?1, ?2, ?3, ?4)",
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
                detail: json!({ "clause_id": clause_id, "check_id": check_id }),
            },
        )?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    #[test]
    fn save_writes_edit_and_audit_in_one_txn() {
        let mut conn = setup();
        save_impl(
            &mut conn,
            "GB1",
            "8.0.1",
            "CK-02",
            &json!({ "limit_text": "应使用双臂电桥法", "certified": true }),
            Some("张工".into()),
        )
        .unwrap();
        let got: String = conn
            .query_row(
                "SELECT \"values\" FROM checkpoints WHERE checkpoint_ns='check_plan_edits'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(got.contains("双臂电桥法"));
        let (action, actor): (String, Option<String>) = conn
            .query_row("SELECT action, actor FROM audit_log", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(action, "checkpoint_certified");
        assert_eq!(actor.as_deref(), Some("张工"));
    }
}
