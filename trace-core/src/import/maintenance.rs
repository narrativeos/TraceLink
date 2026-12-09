// ============================================================================
// 标准本体标引阶段（可重跑的一等步骤）
// ----------------------------------------------------------------------------
// - run_standard_ontology_stage：按依赖顺序重跑 scope → chapter_onto → clause_onto
//   三阶段（force 强制重新抽取，覆盖旧标引在 register_* 的事务内完成）。
// - 调用方：标准详情「重新标引本体」（rerun_standard_ontology，worker 线程）
//   / 导入管线本体阶段。
// - 锁纪律：LLM 调用均在锁外执行（避免持全局锁阻塞 HTTP 卡死前端）。
// ============================================================================
use crate::db::DbState;
use crate::import::{chapter_onto, clause_onto, llm, scope};
use serde_json::{json, Value};

/// scope/标准级本体补全（复用导入管线 scope 阶段：extract_standard_scope + register_standard_ontology）
/// 返回 Ok(true)=scope_metadata 已写入 / Ok(false)=无范围文本或 LLM 抽取失败（可重试，不计失败）
/// `force`：无视既有 scope_metadata 重新抽取（详情「重新标引本体」用）。旧标引的覆盖写在
/// register_standard_ontology 的事务里完成 —— 抽取失败时既有数据不动（WP-11 C3 先算后删）。
/// 锁纪律：逐操作短锁；LLM 调用（分钟级）在锁外执行，不阻塞其他 DB 访问
pub fn backfill_standard_scope_inner(
    state: &DbState,
    standard_id: &str,
    force: bool,
) -> Result<bool, String> {
    // 1) 标准 + 条款（与 get_standard 同构）
    let std_v = {
        let conn = state.lock();
        crate::db::standards::get_standard_impl(&conn, standard_id)?
            .ok_or_else(|| format!("标准不存在: {}", standard_id))?
    };
    // 幂等：已有 scope_metadata → 跳过（force 时不跳）
    if !force
        && std_v
            .get("scope_metadata")
            .map(|v| !v.is_null())
            .unwrap_or(false)
    {
        return Ok(false);
    }
    let clauses: Vec<Value> = std_v
        .get("clauses")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let standard_no = std_v
        .get("standard_no")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let standard_name = std_v
        .get("standard_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let scope_note = std_v
        .get("scope_note")
        .and_then(|v| v.as_str())
        .map(String::from);
    // 2) LLM 设置 + 范围文本
    let s = {
        let conn = state.lock();
        llm::load_settings(&conn)?
    };
    let scope_text = scope::extract_scope_text(&clauses);
    if scope_text.trim().is_empty() {
        return Ok(false);
    }
    // 3) 已有概念 digest（与导入管线一致：smart_digest，概念多时向量检索 top-k）
    let existing_concepts: Vec<Value> = {
        let conn = state.lock();
        conn.prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
            .ok()
            .and_then(|mut st| {
                st.query_map([], |row| {
                    Ok(json!({
                        "id": row.get::<_, String>(0)?,
                        "name": row.get::<_, String>(1)?,
                        "aliases": row.get::<_, Option<String>>(2)?,
                        "parent_id": row.get::<_, Option<String>>(3)?,
                    }))
                })
                .ok()
                .map(|rows| rows.filter_map(|r| r.ok()).collect::<Vec<Value>>())
            })
            .unwrap_or_default()
    };
    // 锁纪律：smart_digest_state 内部短锁 + embedding HTTP 锁外
    // （旧 smart_digest(&conn) 在持全局 DB 锁时做阻塞 HTTP，会卡死前端所有 DB 命令）
    let digest = scope::smart_digest_state(
        &s,
        state,
        &existing_concepts,
        &format!("{} {}", standard_name, scope_text),
    );
    // 4) LLM 抽取（分钟级，锁外；失败 → None，可重试）
    let sm = match scope::extract_standard_scope(
        &s,
        &standard_no,
        &standard_name,
        scope_note.as_deref(),
        &clauses,
        &digest,
    ) {
        Some(sm) => sm,
        None => return Ok(false),
    };
    // 5) 落库：本体标引（覆盖语义）+ scope_metadata 回写
    {
        let mut conn = state.lock();
        scope::register_standard_ontology(&mut conn, standard_id, &sm, &existing_concepts)?;
        conn.execute(
            "UPDATE standards SET scope_metadata = ?1, updated_at = datetime('now') WHERE standard_id = ?2",
            rusqlite::params![sm.to_string(), standard_id],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(true)
}

/// 写标准本体标引统一状态（processing/done/failed/empty）
fn set_standard_onto_status(
    conn: &rusqlite::Connection,
    standard_id: &str,
    status: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE standards SET standard_onto_status = ?1 WHERE standard_id = ?2",
        rusqlite::params![status, standard_id],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// 标准本体标引阶段（可重跑的一等步骤）：按依赖顺序重跑 scope → chapter_onto →
/// clause_onto 三阶段（force 强制重新抽取），覆盖旧标引由各自 register_* 在事务内完成。
/// 调用方：标准详情「重新标引本体」（rerun_standard_ontology，worker 线程）/ 导入管线本体阶段。
/// 全程带状态（processing → done/failed）并通过 emit 推送逐标准进度事件。
/// 锁纪律：复用三个 backfill inner（其内部 LLM 调用均在锁外）。
pub fn run_standard_ontology_stage(
    state: &DbState,
    standard_id: &str,
    emit: impl Fn(&Value),
) -> Result<(), String> {
    let emit_stage = |stage: &str, status: &str, detail: &str| {
        emit(&json!({
            "standardId": standard_id,
            "stage": stage,
            "status": status,
            "detail": detail
        }));
    };
    // 1) 状态 → processing
    {
        let conn = state.lock();
        let _ = set_standard_onto_status(&conn, standard_id, "processing");
    }
    emit_stage("start", "processing", "开始本体标引");
    // 2) 重跑前置：只重置失败计数（连续失败上限是给自动兜底用的，人工重跑必须能越过它）。
    //    WP-11 C3：这里**不再删旧本体** —— 三个 inner 以 force 重新抽取，覆盖删除由 register_*
    //    在各自事务内完成（新结果到手才换旧的）。旧写法「先删后调 LLM」会在 LLM 失败/超时的
    //    几分钟里把本体清空，此时去跑对齐，本体路召回静默为 0。
    {
        let conn = state.lock();
        let _ = conn.execute(
            "UPDATE standards SET clause_onto_fail_count = 0 WHERE standard_id=?1",
            [standard_id],
        );
    }
    // 3) scope（适用范围 + 文档概念）
    emit_stage("scope", "processing", "抽取适用范围（LLM）");
    backfill_standard_scope_inner(state, standard_id, true).map_err(|e| {
        let conn = state.lock();
        let _ = set_standard_onto_status(&conn, standard_id, "failed");
        emit_stage("failed", "failed", &format!("scope 阶段失败: {}", e));
        e
    })?;
    // 4) chapter_onto（章节本体；依赖 scope 的文档概念）
    emit_stage("chapter", "processing", "抽取章节本体（LLM）");
    chapter_onto::backfill_chapter_ontology_inner(state, standard_id, true).map_err(|e| {
        let conn = state.lock();
        let _ = set_standard_onto_status(&conn, standard_id, "failed");
        emit_stage("failed", "failed", &format!("chapter 阶段失败: {}", e));
        e
    })?;
    // 5) clause_onto（条款本体）
    emit_stage("clause", "processing", "抽取条款本体（LLM）");
    clause_onto::backfill_clause_onto_inner(state, standard_id, true).map_err(|e| {
        let conn = state.lock();
        let _ = set_standard_onto_status(&conn, standard_id, "failed");
        emit_stage("failed", "failed", &format!("clause 阶段失败: {}", e));
        e
    })?;
    // 6) 状态终检：阶段没报错 ≠ 数据入库了（backfill 失败时只记日志并返回 Ok(0)），
    //    所以统一状态按库内实况写，而不是照抄「跑完了」。
    let status = {
        let conn = state.lock();
        finalize_standard_onto_status(&conn, standard_id)
    };
    emit_stage(
        status,
        status,
        if status == "done" {
            "完成"
        } else {
            "完成但本体不完整"
        },
    );
    Ok(())
}

/// 标准本体统一状态终检（与导入管线同口径，两处共用这一个判定点）：
/// 章节缺失，或条款标引终检已写 'failed'（有可测条款但 0 边）→ 'failed'，否则 'done'。
///
/// 报告侧的 A/B 段终检（`835895f`）在标准侧的同构件：状态必须描述数据，不能描述流程。
pub(crate) fn finalize_standard_onto_status(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> &'static str {
    let ch_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM standard_chapters WHERE standard_id=?1",
            [standard_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let clause_status: Option<String> = conn
        .query_row(
            "SELECT clause_onto_status FROM standards WHERE standard_id=?1",
            [standard_id],
            |r| r.get(0),
        )
        .ok()
        .flatten();
    let status = if ch_count == 0 || clause_status.as_deref() == Some("failed") {
        "failed"
    } else {
        "done"
    };
    let _ = set_standard_onto_status(conn, standard_id, status);
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema;
    use std::sync::Arc;
    use std::sync::Mutex;

    /// 内存库 + 完整迁移（与 app 启动同一迁移路径）
    fn test_state() -> DbState {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        schema::migrate(&conn).unwrap();
        DbState {
            conn: Arc::new(Mutex::new(conn)),
        }
    }

    /// WP-11 C3 门禁：「重新标引本体」不得先删数据再调 LLM。
    /// 判据取源码顺序而非行为：删除动作若留在 LLM 之前，LLM 失败/超时的窗口里本体是空的
    /// （对齐的本体路召回静默为 0），而这个窗口只有接上真实 LLM 才跑得出来。
    /// 正确写法是三个 inner 带 force 重新抽取，覆盖删除由 register_* 在各自事务内完成。
    #[test]
    fn rerun_stage_deletes_nothing_before_llm() {
        let src = include_str!("maintenance.rs");
        // 探针名用拼接：写成字面量会先匹配到本测试自身（门禁空转）
        let sig = ["pub fn ", "run_standard_ontology_stage"].concat();
        let start = src.find(&sig).unwrap();
        let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
        assert!(
            !body.contains("DELETE FROM"),
            "重跑阶段仍在 LLM 之前删除本体数据（C3 数据真空窗口）：{}",
            body.lines()
                .filter(|l| l.contains("DELETE FROM"))
                .collect::<Vec<_>>()
                .join(" | ")
        );
        // 三个 inner 必须以 force=true 调用（否则旧数据会让 inner 直接跳过，重跑变成空转）
        for f in [
            "backfill_standard_scope_inner",
            "backfill_chapter_ontology_inner",
            "backfill_clause_onto_inner",
        ] {
            assert!(
                body.contains(&format!("{}(state, standard_id, true)", f)),
                "重跑阶段应以 force=true 调用 {}",
                f
            );
        }
    }

    fn insert_standards(state: &DbState, ids: &[&str]) {
        let conn = state.lock();
        for (i, id) in ids.iter().enumerate() {
            conn.execute(
                "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES (?1, ?2, ?3)",
                rusqlite::params![id, format!("GB {}", i + 1), format!("标准{}", i + 1)],
            )
            .unwrap();
        }
    }

    #[test]
    fn scope_backfill_idempotent_skip() {
        let state = test_state();
        insert_standards(&state, &["s1"]);
        let conn = state.lock();
        conn.execute(
            "UPDATE standards SET scope_metadata = '{\"scope_text\":\"已有\"}' WHERE standard_id = 's1'",
            [],
        )
        .unwrap();
        drop(conn);
        // 已有 scope_metadata → 幂等跳过（Ok(false)，不触 LLM）
        assert!(!backfill_standard_scope_inner(&state, "s1", false).unwrap());
        // 标准不存在 → Err
        assert!(backfill_standard_scope_inner(&state, "nope", false).is_err());
    }

    // ---- WP-11 C2：统一状态终检（阶段没报错 ≠ 数据入库了）----

    fn seeded() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        schema::migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB 1','标准1')",
            [],
        )
        .unwrap();
        conn
    }

    fn std_status(conn: &rusqlite::Connection) -> Option<String> {
        conn.query_row(
            "SELECT standard_onto_status FROM standards WHERE standard_id='s1'",
            [],
            |r| r.get::<_, Option<String>>(0),
        )
        .unwrap()
    }

    #[test]
    fn unified_status_is_done_only_with_chapters_and_clause_data() {
        let conn = seeded();
        conn.execute(
            "INSERT INTO standard_chapters (standard_id, chapter_id) VALUES ('s1','1')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE standards SET clause_onto_status='done' WHERE standard_id='s1'",
            [],
        )
        .unwrap();
        assert_eq!(finalize_standard_onto_status(&conn, "s1"), "done");
        assert_eq!(std_status(&conn).as_deref(), Some("done"));
    }

    #[test]
    fn unified_status_follows_clause_final_check() {
        // 章节齐、三个 inner 都没报错，但条款终检判 failed（有可测条款 0 边）→ 统一状态不得报 done
        let conn = seeded();
        conn.execute(
            "INSERT INTO standard_chapters (standard_id, chapter_id) VALUES ('s1','1')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE standards SET clause_onto_status='failed' WHERE standard_id='s1'",
            [],
        )
        .unwrap();
        assert_eq!(finalize_standard_onto_status(&conn, "s1"), "failed");
        assert_eq!(std_status(&conn).as_deref(), Some("failed"));
    }

    #[test]
    fn unified_status_is_failed_without_chapters() {
        let conn = seeded();
        conn.execute(
            "UPDATE standards SET clause_onto_status='done' WHERE standard_id='s1'",
            [],
        )
        .unwrap();
        assert_eq!(finalize_standard_onto_status(&conn, "s1"), "failed");
    }

    #[test]
    fn unified_status_ignores_absent_clause_status() {
        // clause_onto_status 为 NULL（从未标引）时不因它而 failed —— 章节齐即 done
        let conn = seeded();
        conn.execute(
            "INSERT INTO standard_chapters (standard_id, chapter_id) VALUES ('s1','1')",
            [],
        )
        .unwrap();
        assert_eq!(finalize_standard_onto_status(&conn, "s1"), "done");
    }
}
