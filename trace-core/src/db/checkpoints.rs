// ---- WP-4 抽取（壳 desktop-app/src/commands/db/checkpoints.rs → impl）----
pub fn checkpoint_put_impl(
    db: &crate::db::DbState,
    thread_id: String,
    checkpoint_ns: String,
    checkpoint: String,
    metadata: Option<String>,
    new_writes: Option<String>,
) -> Result<String, String> {
    let conn = db.lock();
    // 从 checkpoint JSON 中提取 id
    let cp: serde_json::Value = serde_json::from_str(&checkpoint).map_err(|e| e.to_string())?;
    let checkpoint_id = cp
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("0")
        .to_string();
    let parent_id = cp
        .get("parent_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    conn.execute(
        "INSERT OR REPLACE INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, parent_id, \"values\", pending_writes, metadata)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            thread_id,
            checkpoint_ns,
            checkpoint_id,
            parent_id,
            checkpoint,
            new_writes,
            metadata,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(checkpoint_id)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/checkpoints.rs → impl）----
pub fn checkpoint_put_writes_impl(
    db: &crate::db::DbState,
    thread_id: String,
    checkpoint_ns: String,
    checkpoint_id: String,
    task_id: String,
    writes: String,
) -> Result<(), String> {
    let conn = db.lock();
    // 追加到 pending_writes
    conn.execute(
        "UPDATE checkpoints SET pending_writes = ?1 WHERE thread_id = ?2 AND checkpoint_ns = ?3 AND checkpoint_id = ?4",
        rusqlite::params![
            format!("{}|{}:{}", writes, task_id, checkpoint_id),
            thread_id,
            checkpoint_ns,
            checkpoint_id,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/checkpoints.rs → impl）----
pub fn checkpoint_get_tuple_impl(
    db: &crate::db::DbState,
    thread_id: String,
    checkpoint_ns: String,
    checkpoint_id: Option<String>,
) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock();
    let sql = if checkpoint_id.is_some() {
        "SELECT \"values\", pending_writes, metadata, parent_id FROM checkpoints WHERE thread_id = ?1 AND checkpoint_ns = ?2 AND checkpoint_id = ?3"
    } else {
        "SELECT \"values\", pending_writes, metadata, parent_id FROM checkpoints WHERE thread_id = ?1 AND checkpoint_ns = ?2 ORDER BY created_at DESC LIMIT 1"
    };

    #[allow(clippy::type_complexity)]
    let result: Option<(String, Option<String>, Option<String>, Option<String>)> =
        if let Some(cid) = checkpoint_id {
            conn.query_row(
                sql,
                rusqlite::params_from_iter([thread_id, checkpoint_ns, cid]),
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .ok()
        } else {
            conn.query_row(
                sql,
                rusqlite::params_from_iter([thread_id, checkpoint_ns]),
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .ok()
        };

    if let Some((values, pending, metadata, parent_id)) = result {
        let cp: serde_json::Value = serde_json::from_str(&values).map_err(|e| e.to_string())?;
        Ok(Some(serde_json::json!({
            "checkpoint": cp,
            "pending_writes": pending.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
            "metadata": metadata.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
            "parent_id": parent_id,
        })))
    } else {
        Ok(None)
    }
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/checkpoints.rs → impl）----
pub fn checkpoint_list_impl(
    db: &crate::db::DbState,
    thread_id: String,
    checkpoint_ns: Option<String>,
    limit: Option<i32>,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    let ns = checkpoint_ns.unwrap_or_default();
    let lim = limit.unwrap_or(100);

    let mut stmt = conn
        .prepare("SELECT checkpoint_id, parent_id, metadata, created_at FROM checkpoints WHERE thread_id = ?1 AND checkpoint_ns = ?2 ORDER BY created_at DESC LIMIT ?3")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![thread_id, ns, lim], |row| {
            Ok(serde_json::json!({
                "checkpoint_id": row.get::<_, String>(0)?,
                "parent_id": row.get::<_, Option<String>>(1)?,
                "metadata": row.get::<_, Option<String>>(2)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
                "created_at": row.get::<_, String>(3)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/checkpoints.rs → impl）----
pub fn checkpoint_delete_thread_impl(
    db: &crate::db::DbState,
    thread_id: String,
) -> Result<(), String> {
    let conn = db.lock();
    conn.execute(
        "DELETE FROM checkpoints WHERE thread_id = ?1",
        rusqlite::params![thread_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
