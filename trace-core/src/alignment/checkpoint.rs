// ============================================================================
// 流水线检查点读写（P5-C1，I3 红线）
// ----------------------------------------------------------------------------
// 与前端 saveCheckpoint/loadCheckpoint/deleteCheckpoints 读写同一份数据：
//   - 表 checkpoints，checkpoint_ns = "pipeline"
//   - checkpoint_id 约定与 checkpoint_put 一致：从 state JSON 取 "id" 字段，缺省 "0"
//     （前端流水线 state 无 id 字段 → 恒为 "0"，INSERT OR REPLACE 覆盖同一行）
//   - 读取取最新行（ORDER BY created_at DESC LIMIT 1，与 checkpoint_get_tuple 一致）
// 前端写入的旧 checkpoint 可读（I3），Rust 写入的 checkpoint 前端续跑亦可读。
// ============================================================================
use rusqlite::Connection;
use serde_json::Value;

use super::state::PipelineState;

/// 检查点命名空间（与前端 saveCheckpoint(threadId, "pipeline", ...) 一致）
pub const PIPELINE_NS: &str = "pipeline";

/// 保存流水线状态为检查点（覆盖写，与前端 saveState 语义一致）
pub fn save_pipeline_state(
    conn: &Connection,
    thread_id: &str,
    state: &PipelineState,
) -> Result<(), String> {
    let json = serde_json::to_string(state).map_err(|e| e.to_string())?;
    // checkpoint_id 约定与 checkpoint_put 一致：state JSON 的 "id" 字段，缺省 "0"
    let v: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let checkpoint_id = v
        .get("id")
        .and_then(|x| x.as_str())
        .unwrap_or("0")
        .to_string();
    conn.execute(
        "INSERT OR REPLACE INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, parent_id, \"values\", pending_writes, metadata)
         VALUES (?1, ?2, ?3, NULL, ?4, NULL, NULL)",
        rusqlite::params![thread_id, PIPELINE_NS, checkpoint_id, json],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 读取最新流水线检查点（与前端 loadCheckpoint 同源）；无检查点或解析失败 → None
pub fn load_pipeline_state(conn: &Connection, thread_id: &str) -> Option<PipelineState> {
    let raw: String = conn
        .query_row(
            "SELECT \"values\" FROM checkpoints WHERE thread_id = ?1 AND checkpoint_ns = ?2 ORDER BY created_at DESC LIMIT 1",
            rusqlite::params![thread_id, PIPELINE_NS],
            |row| row.get(0),
        )
        .ok()?;
    serde_json::from_str::<PipelineState>(&raw).ok()
}

/// 删除会话全部检查点（与前端 deleteCheckpoints / checkpoint_delete_thread 一致）
pub fn delete_pipeline_checkpoints(conn: &Connection, thread_id: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM checkpoints WHERE thread_id = ?1",
        rusqlite::params![thread_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute(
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
            )",
            [],
        )
        .unwrap();
        conn
    }

    /// I3 兼容：前端写入的 checkpoint（checkpoint_id="0"，values 为 JSON 串）Rust 可读
    #[test]
    fn reads_frontend_written_checkpoint() {
        let conn = test_conn();
        let frontend_json = r#"{"kind":"alignment","matchedStandardIds":["s1"],"verificationPlans":[{"plan_id":"p1"}]}"#;
        conn.execute(
            "INSERT INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, \"values\") VALUES ('t1', 'pipeline', '0', ?1)",
            [frontend_json],
        )
        .unwrap();
        let st = load_pipeline_state(&conn, "t1").unwrap();
        assert!(st.is_alignment());
        assert_eq!(st.matched_standard_ids, Some(json!(["s1"])));
        assert_eq!(
            st.extra.get("verificationPlans").unwrap(),
            &json!([{"plan_id": "p1"}])
        );
    }

    /// Rust 写入 → 前端可读：values 列是标准 JSON 串，checkpoint_id="0"
    #[test]
    fn writes_frontend_readable_checkpoint() {
        let conn = test_conn();
        let mut st = PipelineState::new_alignment(
            json!([{"standard_id": "s1"}]),
            json!({"report_id": "r1"}),
        );
        st.matched_standard_ids = Some(json!(["s1"]));
        save_pipeline_state(&conn, "t1", &st).unwrap();

        let (cid, values): (String, String) = conn
            .query_row(
                "SELECT checkpoint_id, \"values\" FROM checkpoints WHERE thread_id='t1' AND checkpoint_ns='pipeline'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(cid, "0");
        let v: Value = serde_json::from_str(&values).unwrap();
        assert_eq!(v["kind"], "alignment");
        assert_eq!(v["matchedStandardIds"][0], "s1");
    }

    /// 覆盖写：多次保存只留一行（INSERT OR REPLACE 同一 checkpoint_id）
    #[test]
    fn overwrite_single_row() {
        let conn = test_conn();
        let mut st = PipelineState::new_alignment(json!([]), json!({}));
        save_pipeline_state(&conn, "t1", &st).unwrap();
        st.matched_standard_ids = Some(json!(["s1", "s2"]));
        save_pipeline_state(&conn, "t1", &st).unwrap();

        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM checkpoints WHERE thread_id='t1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        let loaded = load_pipeline_state(&conn, "t1").unwrap();
        assert_eq!(loaded.matched_standard_ids, Some(json!(["s1", "s2"])));
    }

    /// 删除：delete_pipeline_checkpoints 清空该 thread 全部检查点
    #[test]
    fn delete_all() {
        let conn = test_conn();
        let st = PipelineState::new_alignment(json!([]), json!({}));
        save_pipeline_state(&conn, "t1", &st).unwrap();
        delete_pipeline_checkpoints(&conn, "t1").unwrap();
        assert!(load_pipeline_state(&conn, "t1").is_none());
    }

    /// 无检查点 → None（不报错）
    #[test]
    fn missing_returns_none() {
        let conn = test_conn();
        assert!(load_pipeline_state(&conn, "nope").is_none());
    }
}
