// ============================================================================
// 标准级适配门控 diff 日志（P4c 退役观测）
// ----------------------------------------------------------------------------
// 本体门控 vs 硬编码 scope_metadata 门控双跑**全量**比较记录（含一致行，提供分母）。
// 连续 N≥5 个真实会话差异率 = 0 → 删 standardApplicability.js 硬编码路径。
// 逻辑均为 &Connection 自由函数（便于单测），#[tauri::command] 仅做加锁包装。
// ============================================================================
use rusqlite::Connection;
use serde_json::{json, Value};

/// 写入一条比较记录（is_diff 由 verdict 是否一致导出）
#[allow(clippy::too_many_arguments)]
pub fn insert(
    conn: &Connection,
    session_id: Option<&str>,
    standard_id: &str,
    standard_no: Option<&str>,
    ontology_verdict: &str,
    hardcoded_verdict: &str,
    ontology_detail: Option<&str>,
    hardcoded_detail: Option<&str>,
) -> Result<(), String> {
    let is_diff: i32 = if ontology_verdict == hardcoded_verdict {
        0
    } else {
        1
    };
    conn.execute(
        "INSERT INTO scope_diff_log (session_id, standard_id, standard_no, ontology_verdict, hardcoded_verdict, ontology_detail, hardcoded_detail, is_diff)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![session_id, standard_id, standard_no, ontology_verdict, hardcoded_verdict, ontology_detail, hardcoded_detail, is_diff],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 记录一条标准级适配门控比较（全量记录，is_diff 由 verdict 是否一致导出）
/// 全量而非仅差异：退役判据需要分母（连续 N≥5 会话差异率=0）。
#[allow(clippy::too_many_arguments)]
/// 查询比较记录（默认全部；only_diffs=true 时仅差异行）
pub fn list(
    conn: &Connection,
    session_id: Option<&str>,
    only_diffs: bool,
    limit: i32,
) -> Result<Vec<Value>, String> {
    let limit = limit.min(500);
    let base = "SELECT id, session_id, standard_id, standard_no, ontology_verdict, hardcoded_verdict, ontology_detail, hardcoded_detail, is_diff, created_at FROM scope_diff_log";
    let mut where_parts: Vec<String> = Vec::new();
    let mut params: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(sid) = session_id {
        where_parts.push(format!("session_id=?{}", params.len() + 1));
        params.push(Box::new(sid.to_string()));
    }
    if only_diffs {
        where_parts.push("is_diff=1".to_string());
    }
    params.push(Box::new(limit));
    let sql = format!(
        "{} {} ORDER BY id DESC LIMIT ?{}",
        base,
        if where_parts.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", where_parts.join(" AND "))
        },
        params.len()
    );
    let map_row = |r: &rusqlite::Row| -> rusqlite::Result<Value> {
        Ok(json!({
            "id": r.get::<_, i64>(0)?,
            "session_id": r.get::<_, Option<String>>(1)?,
            "standard_id": r.get::<_, String>(2)?,
            "standard_no": r.get::<_, Option<String>>(3)?,
            "ontology_verdict": r.get::<_, String>(4)?,
            "hardcoded_verdict": r.get::<_, String>(5)?,
            "ontology_detail": r.get::<_, Option<String>>(6)?,
            "hardcoded_detail": r.get::<_, Option<String>>(7)?,
            "is_diff": r.get::<_, i64>(8)?,
            "created_at": r.get::<_, String>(9)?,
        }))
    };
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let iter = stmt
        .query_map(
            rusqlite::params_from_iter(params.iter().map(|p| p.as_ref())),
            map_row,
        )
        .map_err(|e| e.to_string())?;
    Ok(iter.filter_map(|r| r.ok()).collect())
}

/// 查询 scope diff 日志（默认返回全部比较记录；only_diffs=true 时仅返回差异行）
/// 统计：总体差异率 + 最近会话明细（退役判据：连续 N≥5 会话差异率=0）
pub fn stats(conn: &Connection) -> Result<Value, String> {
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM scope_diff_log", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let diff_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM scope_diff_log WHERE is_diff=1",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let sessions: i64 = conn
        .query_row(
            "SELECT COUNT(DISTINCT session_id) FROM scope_diff_log WHERE session_id IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    // 本体弃权（标引不完整，ontology_detail 前缀 [gated=false]）占比——弃权高说明本体覆盖不足，非实质差异
    let abstained: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM scope_diff_log WHERE ontology_detail LIKE '[gated=false]%'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    // 最近 10 个会话各自的 total/diffs（判据看的是「每个会话都 0 差异」而非全局均值）
    let mut stmt = conn
        .prepare(
            "SELECT session_id, COUNT(*), SUM(is_diff) FROM scope_diff_log
             WHERE session_id IS NOT NULL GROUP BY session_id ORDER BY MAX(id) DESC LIMIT 10",
        )
        .map_err(|e| e.to_string())?;
    let recent: Vec<Value> = stmt
        .query_map([], |r| {
            Ok(json!({
                "session_id": r.get::<_, String>(0)?,
                "total": r.get::<_, i64>(1)?,
                "diffs": r.get::<_, i64>(2)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    // 最近会话中零差异的会话数（≥5 即可评估退役）
    let clean_sessions = recent
        .iter()
        .filter(|s| s["diffs"].as_i64() == Some(0))
        .count() as i64;
    Ok(json!({
        "total": total,
        "diff_count": diff_count,
        "diff_rate": if total > 0 { diff_count as f64 / total as f64 } else { 0.0 },
        "sessions": sessions,
        "abstained": abstained,
        "recent_sessions": recent,
        "clean_sessions": clean_sessions,
    }))
}

/// scope diff 统计（command 包装）
// ---- WP-4 抽取（壳 desktop-app/src/commands/db/scope_diff.rs → impl）----
#[allow(clippy::too_many_arguments)]
pub fn log_scope_diff_impl(
    db: &crate::db::DbState,
    session_id: Option<String>,
    standard_id: String,
    standard_no: Option<String>,
    ontology_verdict: String,
    hardcoded_verdict: String,
    ontology_detail: Option<String>,
    hardcoded_detail: Option<String>,
) -> Result<(), String> {
    let conn = db.lock();
    insert(
        &conn,
        session_id.as_deref(),
        &standard_id,
        standard_no.as_deref(),
        &ontology_verdict,
        &hardcoded_verdict,
        ontology_detail.as_deref(),
        hardcoded_detail.as_deref(),
    )
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/scope_diff.rs → impl）----
pub fn list_scope_diff_log_impl(
    db: &crate::db::DbState,
    session_id: Option<String>,
    only_diffs: Option<bool>,
    limit: Option<i32>,
) -> Result<Vec<Value>, String> {
    let conn = db.lock();
    list(
        &conn,
        session_id.as_deref(),
        only_diffs.unwrap_or(false),
        limit.unwrap_or(100),
    )
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/scope_diff.rs → impl）----
pub fn scope_diff_stats_impl(db: &crate::db::DbState) -> Result<Value, String> {
    let conn = db.lock();
    stats(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;

    fn migrated() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn
    }

    /// v43：scope_diff_log 具备 is_diff 列（全量比较的分母基础）
    #[test]
    fn test_v43_scope_diff_has_is_diff() {
        let conn = migrated();
        let has: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('scope_diff_log') WHERE name='is_diff'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has, 1, "scope_diff_log 应含 is_diff 列");
    }

    /// 一致行写 is_diff=0、差异行写 is_diff=1；stats 有真实分母（非恒 100%）
    #[test]
    fn test_insert_derives_is_diff_and_stats_has_denominator() {
        let conn = migrated();
        // 会话 s1：4 次比较，其中 1 次差异
        for (i, (o, h)) in [
            ("applies", "applies"),
            ("applies", "applies"),
            ("not_applicable", "not_applicable"),
            ("applies", "not_applicable"),
        ]
        .iter()
        .enumerate()
        {
            insert(
                &conn,
                Some("s1"),
                &format!("std{i}"),
                Some("GB-x"),
                o,
                h,
                Some("[gated=true] ok"),
                Some("[gated=true] ok"),
            )
            .unwrap();
        }
        // 会话 s2：3 次比较，全一致（本体弃权 1 次）
        for (i, (o, h, det)) in [
            ("applies", "applies", "[gated=false] 标引不完整"),
            ("applies", "applies", "[gated=true] ok"),
            ("not_applicable", "not_applicable", "[gated=true] ok"),
        ]
        .iter()
        .enumerate()
        {
            insert(
                &conn,
                Some("s2"),
                &format!("std{i}"),
                None,
                o,
                h,
                Some(det),
                Some("[gated=true] ok"),
            )
            .unwrap();
        }

        let s = stats(&conn).unwrap();
        assert_eq!(s["total"], 7, "分母应为全部比较数而非差异数");
        assert_eq!(s["diff_count"], 1);
        assert!(
            (s["diff_rate"].as_f64().unwrap() - 1.0 / 7.0).abs() < 1e-9,
            "diff_rate 应为 1/7，实际 {:?}",
            s["diff_rate"]
        );
        assert_eq!(s["sessions"], 2);
        assert_eq!(s["abstained"], 1, "应统计到 1 条本体弃权记录");
        assert_eq!(s["clean_sessions"], 1, "仅 s2 为零差异会话");
        assert_eq!(s["recent_sessions"].as_array().unwrap().len(), 2);
    }

    /// list：默认返回全量，only_diffs=true 仅差异行，session_id 过滤生效
    #[test]
    fn test_list_filters() {
        let conn = migrated();
        insert(
            &conn,
            Some("s1"),
            "a",
            None,
            "applies",
            "applies",
            None,
            None,
        )
        .unwrap();
        insert(
            &conn,
            Some("s1"),
            "b",
            None,
            "applies",
            "not_applicable",
            None,
            None,
        )
        .unwrap();
        insert(
            &conn,
            Some("s2"),
            "c",
            None,
            "applies",
            "applies",
            None,
            None,
        )
        .unwrap();

        assert_eq!(list(&conn, None, false, 100).unwrap().len(), 3);
        let diffs = list(&conn, None, true, 100).unwrap();
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0]["standard_id"], "b");
        assert_eq!(list(&conn, Some("s2"), false, 100).unwrap().len(), 1);
        // session_id + only_diffs 组合（s2 无差异）
        assert!(list(&conn, Some("s2"), true, 100).unwrap().is_empty());
    }
}
