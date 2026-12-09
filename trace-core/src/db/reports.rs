/// 保存报告（真 upsert：存在则 UPDATE / 不存在则 INSERT）。
/// ⚠️ 不能用 INSERT OR REPLACE：其冲突解决是「先 DELETE 冲突行再 INSERT」，
/// foreign_keys=ON 时会触发 sessions.report_id 的 ON DELETE CASCADE，
/// 静默删除该报告的全部对齐会话（及子表）与预检结果。
pub fn save_report_impl(
    conn: &rusqlite::Connection,
    report: &serde_json::Value,
) -> Result<String, String> {
    let report_id = report
        .get("report_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if report_id.is_empty() {
        return Err("report_id 不能为空".into());
    }
    let params = rusqlite::params![
        report_id,
        report.get("report_no").and_then(|v| v.as_str()),
        report.get("product_name").and_then(|v| v.as_str()),
        report.get("product_model").and_then(|v| v.as_str()),
        report.get("voltage_class").and_then(|v| v.as_str()),
        report.get("capacity").and_then(|v| v.as_str()),
        report.get("connection_group").and_then(|v| v.as_str()),
        report.get("tap_type").and_then(|v| v.as_str()),
        report.get("installation").and_then(|v| v.as_str()),
        report.get("manufacturer").and_then(|v| v.as_str()),
        report.get("test_date").and_then(|v| v.as_str()),
        report.get("received_date").and_then(|v| v.as_str()),
        report.get("report_date").and_then(|v| v.as_str()),
        report.get("test_env").and_then(|v| v.as_str()),
        report
            .get("declared_standards")
            .and_then(|v| serde_json::to_string(v).ok()),
        report.get("front_conclusion").and_then(|v| v.as_str()),
        report
            .get("subject")
            .and_then(|v| serde_json::to_string(v).ok()),
        report.get("source_file").and_then(|v| v.as_str()),
        report.get("domain_id").and_then(|v| v.as_str()),
        report.get("pdf_path").and_then(|v| v.as_str()),
    ];
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM reports WHERE report_id=?1",
            [report_id.as_str()],
            |_| Ok(()),
        )
        .is_ok();
    if exists {
        conn.execute(
            "UPDATE reports SET report_no=?2, product_name=?3, product_model=?4, voltage_class=?5, capacity=?6, connection_group=?7, tap_type=?8, installation=?9, manufacturer=?10, test_date=?11, received_date=?12, report_date=?13, test_env=?14, declared_standards=?15, front_conclusion=?16, subject=?17, source_file=?18, domain_id=?19, pdf_path=?20 WHERE report_id=?1",
            params,
        )
    } else {
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, product_model, voltage_class, capacity, connection_group, tap_type, installation, manufacturer, test_date, received_date, report_date, test_env, declared_standards, front_conclusion, subject, source_file, domain_id, pdf_path)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params,
        )
    }
    .map_err(|e| e.to_string())?;
    Ok(report_id)
}

/// 重新标引报告本体（可重跑的一等步骤）：worker 线程异步执行本体阶段，
/// 逐报告推送 report://ontology-progress 进度事件。用户可切换更大模型后重跑。
pub fn get_report_impl(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<Option<serde_json::Value>, String> {
    let row: Option<String> = conn
        .query_row(
            "SELECT json_object('report_id', report_id, 'report_no', report_no, 'product_name', product_name, 'product_model', product_model, 'voltage_class', voltage_class, 'capacity', capacity, 'connection_group', connection_group, 'tap_type', tap_type, 'installation', installation, 'manufacturer', manufacturer, 'test_date', test_date, 'test_env', test_env, 'declared_standards', declared_standards, 'front_conclusion', front_conclusion, 'subject', subject, 'source_file', source_file, 'domain_id', domain_id, 'pdf_path', pdf_path, 'report_onto_status', report_onto_status, 'created_at', created_at) FROM reports WHERE report_id = ?1",
            rusqlite::params![report_id],
            |row| row.get(0),
        )
        .ok();

    let mut result: serde_json::Value = match row {
        Some(s) => serde_json::from_str::<serde_json::Value>(&s).map_err(|e| e.to_string())?,
        None => return Ok(None),
    };

    // declared_standards / subject 在 DB 中为 JSON 字符串，需解析为数组/对象
    // （与 report_items.measured_values 的解析方式一致；否则前端 .join/.map 会崩溃）
    if let Some(map) = result.as_object_mut() {
        for key in ["declared_standards", "subject"] {
            if let Some(serde_json::Value::String(s)) = map.get(key) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
                    map.insert(key.to_string(), v);
                }
            }
        }
    }

    // 加载 test_items（chapter_id/chapter_title：v15 层级对齐，报告项章节信号）
    let mut stmt = conn
        .prepare("SELECT item_id, name, section_ref, page_no, test_method, item_conclusion, measured_values, chapter_id, chapter_title, table_data FROM report_items WHERE report_id = ?1")
        .map_err(|e| e.to_string())?;
    let items: Vec<serde_json::Value> = stmt
        .query_map(rusqlite::params![report_id], |row| {
            Ok(serde_json::json!({
                "item_id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "section_ref": row.get::<_, Option<String>>(2)?,
                "page_no": row.get::<_, Option<i32>>(3)?,
                "test_method": row.get::<_, Option<String>>(4)?,
                "item_conclusion": row.get::<_, Option<String>>(5)?,
                "measured_values": row.get::<_, Option<String>>(6)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
                "chapter_id": row.get::<_, Option<String>>(7)?,
                "chapter_title": row.get::<_, Option<String>>(8)?,
                "table_data": row.get::<_, Option<String>>(9)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    if let Some(map) = result.as_object_mut() {
        map.insert("test_items".to_string(), serde_json::json!(items));
    }
    Ok(Some(result))
}

/// 报告原始 PDF 路径（报告详情「原文对照」用）
/// 优先读 pdf_path 列（导入时持久化的绝对路径）；回退 source_file → project.json 解析。
/// 返回 { path, fileName, exists }；无可用路径时返回 None。
/// 删除报告核心逻辑（conn 版，供测试复用）：
/// 除实体本身外，级联清理无 FK 约束的派生数据（checkpoints / scope_diff_log /
/// review_provenance / report_item 向量），审计留痕。
pub fn delete_report_impl(conn: &mut rusqlite::Connection, report_id: &str) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    // WP-38：删报告级联清掉整批结论，计数必须在删之前取
    let sessions: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE report_id = ?1",
            rusqlite::params![report_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    // 无 FK 约束的派生数据，须在删 sessions 之前清理（子查询依赖 sessions 行尚存）：
    // - checkpoints：thread_id = alignment_id（pipeline / check_plans 等全部命名空间）
    // - scope_diff_log：session_id = alignment_id（标准侧由 delete_standard 清理）
    // - review_provenance：alignment_id = alignment_id（标准侧由 delete_standard 清理）
    for sql in [
        "DELETE FROM checkpoints WHERE thread_id IN (SELECT alignment_id FROM sessions WHERE report_id = ?1)",
        "DELETE FROM scope_diff_log WHERE session_id IN (SELECT alignment_id FROM sessions WHERE report_id = ?1)",
        "DELETE FROM review_provenance WHERE alignment_id IN (SELECT alignment_id FROM sessions WHERE report_id = ?1)",
    ] {
        tx.execute(sql, rusqlite::params![report_id]).map_err(|e| e.to_string())?;
    }
    // report_item 向量：ref_id 格式 "report_no#item_id"，按 report_no 前缀删除
    // （与 report_pipeline 重导入时的清理模式一致；report_no 为空则跳过）
    if let Ok(rno) = tx.query_row(
        "SELECT report_no FROM reports WHERE report_id = ?1",
        rusqlite::params![report_id],
        |r| r.get::<_, Option<String>>(0),
    ) {
        if let Some(rno) = rno.filter(|s| !s.is_empty()) {
            tx.execute(
                "DELETE FROM embeddings WHERE collection='report_item'
                 AND substr(ref_id, 1, instr(ref_id, '#') - 1) = ?1",
                rusqlite::params![rno],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    // 当前 schema（v31+）sessions.report_id 已有 ON DELETE CASCADE，删 reports 行会自动级联；
    // 此处手动删除保留以兼容旧版本库（早期外键无 CASCADE），无害
    // （session_standards/mappings/check_results 等子表均有 CASCADE，会随之清理）
    let deleted = tx
        .execute(
            "DELETE FROM sessions WHERE report_id = ?1",
            rusqlite::params![report_id],
        )
        .map_err(|e| e.to_string())?;
    // report_items / report_ontology 有 ON DELETE CASCADE，随 reports 行删除自动清理
    tx.execute(
        "DELETE FROM reports WHERE report_id = ?1",
        rusqlite::params![report_id],
    )
    .map_err(|e| e.to_string())?;
    crate::db::audit::record_entity(
        &tx,
        "reports",
        report_id,
        "report_delete",
        serde_json::json!({ "sessions": sessions, "sessions_deleted": deleted }),
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_reports_impl(conn: &rusqlite::Connection) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = conn
        .prepare("SELECT report_id, report_no, product_name, voltage_class, created_at FROM reports ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(serde_json::json!({
                "report_id": row.get::<_, String>(0)?,
                "report_no": row.get::<_, String>(1)?,
                "product_name": row.get::<_, Option<String>>(2)?,
                "voltage_class": row.get::<_, Option<String>>(3)?,
                "created_at": row.get::<_, String>(4)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/reports.rs → impl）----
pub fn save_report_items_impl(
    db: &crate::db::DbState,
    report_id: String,
    items: Vec<serde_json::Value>,
) -> Result<(), String> {
    let conn = db.lock();
    for item in &items {
        conn.execute(
            "INSERT OR REPLACE INTO report_items (item_id, report_id, name, section_ref, page_no, test_method, item_conclusion, measured_values, table_data)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            rusqlite::params![
                item.get("item_id").and_then(|v| v.as_str()).unwrap_or(""),
                report_id,
                item.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                item.get("section_ref").and_then(|v| v.as_str()),
                item.get("page_no").and_then(|v| v.as_i64()).map(|v| v as i32),
                item.get("test_method").and_then(|v| v.as_str()),
                item.get("item_conclusion").and_then(|v| v.as_str()),
                item.get("measured_values").and_then(|v| serde_json::to_string(v).ok()),
                item.get("table_data").and_then(|v| serde_json::to_string(v).ok()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/reports.rs → impl）----
pub fn rerun_report_ontology_impl(
    db: &crate::db::DbState,
    report_id: String,
) -> Result<(), String> {
    // 校验报告存在
    {
        let conn = db.lock();
        conn.query_row(
            "SELECT 1 FROM reports WHERE report_id=?1",
            rusqlite::params![report_id],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|_| format!("报告不存在: {}", report_id))?;
    }
    // worker 线程异步执行（LLM 调用耗时，不阻塞主线程）
    let app2 = db.clone();
    std::thread::Builder::new()
        .name("report-onto-rerun".into())
        .spawn(move || {
            let state = app2;
            let emit = |_v: &serde_json::Value| {
                let _ = _v; // 事件由宿主 sink 注入
            };
            match crate::import::report_ingest::run_report_ontology_stage(&state, &report_id, emit)
            {
                Ok(n) => crate::import::blog::log(&format!(
                    "[rerun] 报告 {} 本体标引完成（{} 条标引）",
                    report_id, n
                )),
                Err(e) => {
                    let conn = state.lock();
                    let _ = conn.execute(
                        "UPDATE reports SET report_onto_status='failed' WHERE report_id=?1",
                        rusqlite::params![report_id],
                    );
                    eprintln!("[rerun] 报告 {} 本体标引失败: {}", report_id, e);
                }
            }
        })
        .map_err(|e| format!("启动重跑线程失败: {}", e))?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/reports.rs → impl）----
pub fn get_report_pdf_path_impl(
    db: &crate::db::DbState,
    report_id: String,
) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock();
    let (pdf_path, source_file): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT pdf_path, source_file FROM reports WHERE report_id = ?1",
            rusqlite::params![report_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((None, None));
    // 优先：直接持久化的 PDF 绝对路径
    if let Some(p) = pdf_path {
        if !p.is_empty() && std::path::Path::new(&p).is_file() {
            let file_name = std::path::Path::new(&p)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            return Ok(Some(serde_json::json!({
                "path": p,
                "fileName": file_name,
                "exists": true,
            })));
        }
    }
    // 回退：source_file → project.json 解析
    let Some(sf) = source_file else {
        return Ok(None);
    };
    let resolved = crate::import::traceview::resolve_pdf_path_from_source(&sf);
    if let Some(_v) = &resolved {}
    Ok(resolved)
}

#[cfg(test)]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;

    /// get_report：test_items 含 chapter_id/chapter_title（v15 层级对齐，报告项章节信号）
    #[test]
    fn test_get_report_items_chapter_fields() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, chapter_id, chapter_title) VALUES ('i1','r1','绝缘电阻','5','绝缘电阻试验')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name) VALUES ('i2','r1','无章节字段')",
            [],
        )
        .unwrap();

        let r = get_report_impl(&conn, "r1").unwrap().unwrap();
        let items = r["test_items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let i1 = items.iter().find(|i| i["item_id"] == "i1").unwrap();
        assert_eq!(i1["chapter_id"], "5");
        assert_eq!(i1["chapter_title"], "绝缘电阻试验");
        let i2 = items.iter().find(|i| i["item_id"] == "i2").unwrap();
        assert!(i2["chapter_id"].is_null());
        assert!(i2["chapter_title"].is_null());
    }

    /// save_report upsert：覆盖保存已有报告不得级联删除其对齐会话（INSERT OR REPLACE 会）
    #[test]
    fn test_save_report_upsert_keeps_sessions() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('s1','r1','completed')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id) VALUES ('s1','std1','c1','i1')",
            [],
        )
        .unwrap();

        // 覆盖保存（模拟重新导入 / 报告库编辑）
        let report = serde_json::json!({
            "report_id": "r1",
            "report_no": "R1-NEW",
            "product_name": "主变压器",
        });
        save_report_impl(&conn, &report).unwrap();

        // 字段已更新
        let no: String = conn
            .query_row(
                "SELECT report_no FROM reports WHERE report_id='r1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(no, "R1-NEW");
        // 会话与子表保留（INSERT OR REPLACE 会级联删除）
        let s: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE alignment_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(s, 1, "session 不得被级联删除");
        let m: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(m, 1, "mappings 不得被级联删除");

        // 新报告走 INSERT 分支
        let report2 = serde_json::json!({ "report_id": "r2", "report_no": "R2" });
        save_report_impl(&conn, &report2).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM reports", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    /// delete_report：级联清理无 FK 约束的派生数据（checkpoints / scope_diff_log /
    /// review_provenance / report_item 向量），全局 concept 向量保留，审计留痕
    #[test]
    fn test_delete_report_cleans_orphaned_derived_data() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('s1','r1','completed')",
            [],
        )
        .unwrap();
        // 无 FK 约束的派生数据（此前删除后遗留的孤儿）
        conn.execute(
            "INSERT INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, \"values\") VALUES ('s1','pipeline','0','{}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO scope_diff_log (session_id, standard_id, standard_no, ontology_verdict, hardcoded_verdict) VALUES ('s1','std1','GB 1','applies','applies')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO review_provenance (id, alignment_id, standard_id, clause_id, action) VALUES ('p1','s1','std1','c1','accept')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector) VALUES ('report_item','R1#i1','m',2,X'0000000000000000')",
            [],
        )
        .unwrap();
        // 全局 concept 向量必须保留
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector) VALUES ('concept','k1','m',2,X'0000000000000000')",
            [],
        )
        .unwrap();

        delete_report_impl(&mut conn, "r1").unwrap();

        for table in [
            "sessions",
            "checkpoints",
            "scope_diff_log",
            "review_provenance",
        ] {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {}", table), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{} 应被清理", table);
        }
        let ri: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM embeddings WHERE collection='report_item'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ri, 0, "report_item 向量应被清理");
        let cp: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM embeddings WHERE collection='concept'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cp, 1, "concept 向量必须保留");
        let a: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action='report_delete'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(a, 1, "删除应留审计记录");
    }
}
