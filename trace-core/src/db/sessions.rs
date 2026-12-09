use crate::db::audit;
use crate::db::snapshot;

// WP-01（C1）：以下会话写入均为「DELETE 旧行 + 逐行 INSERT 新行」，必须整体在一个事务内。
// 分开 auto-commit 时，中途失败（进程被杀 / 磁盘满 / FK 冲突）会留下「旧数据已删、新数据未写」
// 的空会话 —— 与 `d60b5b6`、`835895f` 修掉的级联清空事故同源。
// 惯用法：锁 → unchecked_transaction → 把 &Transaction 当作 &Connection 交给原函数体 →
// 末尾显式 commit；任何提前 return 都会因 tx 的 Drop 自动 ROLLBACK。

/// 落当次 LLM 归因快照（WP-05 · 结论可采信的第一环）。
///
/// - **只补空不覆盖**（`COALESCE`）：归因属于产出该结论的那一次运行，之后的重新保存 / 审批 /
///   状态更新若改写它，就是拿今天的配置冒充昨天的结论（红线 R-I8）。
/// - 设置直接在同一条连接上读 `settings` 表，前端不经手 ⇒ 归因不可能被前端漏填或伪造。
/// - `llm_temperature` 记的是**判定链路实际使用的 0**（贪心解码），不是用户设置里的温度；
///   复现结论要靠前者（summarize 节点仍走用户温度，它不参与判定）。
pub fn record_llm_attribution(
    conn: &rusqlite::Connection,
    alignment_id: &str,
) -> Result<(), String> {
    let s = crate::import::llm::load_settings(conn)?;
    conn.execute(
        "UPDATE sessions SET
            llm_model = COALESCE(llm_model, ?2),
            llm_temperature = COALESCE(llm_temperature, ?3),
            llm_seed = COALESCE(llm_seed, ?4),
            prompt_version = COALESCE(prompt_version, ?5),
            llm_endpoint_class = COALESCE(llm_endpoint_class, ?6)
         WHERE alignment_id = ?1",
        rusqlite::params![
            alignment_id,
            s.model,
            crate::import::llm::JUDGMENT_TEMPERATURE,
            crate::import::llm::JUDGMENT_SEED,
            crate::prompt_guard::PROMPT_VERSION,
            crate::net_class::attribution_label(&s.base_url),
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 人工复核闭环（A2）：更新单条映射的复核状态 / 复核人 / 复核备注。
/// 返回受影响行数（0 表示该映射不存在，前端可据此提示）。
#[allow(clippy::too_many_arguments)]
/// reviewed_at 用 SQLite datetime('now')（UTC），与 schema 默认值一致，避免引入 chrono 依赖。
pub fn update_mapping_review_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    standard_id: &str,
    clause_id: &str,
    item_id: &str,
    status: &str,
    reviewer: Option<&str>,
    note: Option<&str>,
) -> Result<u64, String> {
    let rows = conn
        .execute(
            "UPDATE mappings
             SET review_status = ?1, reviewer = ?2, reviewed_at = datetime('now'), review_note = ?3
             WHERE alignment_id = ?4 AND standard_id = ?5 AND clause_id = ?6 AND item_id = ?7",
            rusqlite::params![
                status,
                reviewer,
                note,
                alignment_id,
                standard_id,
                clause_id,
                item_id
            ],
        )
        .map_err(|e| e.to_string())?;
    // rows == 0 表示该映射不存在：什么都没改，也就不该留下一条声称改过的记录
    if rows > 0 {
        audit::record_for_session(
            conn,
            alignment_id,
            "mapping_review",
            serde_json::json!({ "clause_id": clause_id, "item_id": item_id, "status": status, "rows": rows }),
        )?;
    }
    Ok(rows as u64)
}

/// WP-09d：从库里重建 `build_matrix` 的输入，重算红绿灯矩阵。
///
/// 为什么要有这一条：矩阵（用户最终看到的结论）此前有两个产出口 —— Rust 流水线一次、前端
/// `matrixBuilder.js` 复核后本地再算一次。第二份算得再一致也是**第二个口径**，且它不改库、不产审计。
/// 现在结论只由 Rust 产出：输入取自本会话已持久化的 mappings / check_results / unmatched /
/// standards / report，判据函数就是流水线用的那一个（`alignment::matrix`）。
///
/// 无校验结果时退回 `build_partial_matrix`（灰色「已匹配，待限值比对」）：**没有判定就不许有绿灯**，
/// 否则验证阶段之前点一次确认，整页条款会凭空变绿。
pub fn recompute_matrix_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let full = get_session_full_impl(conn, alignment_id)?.ok_or("会话不存在")?;
    let mut standards: Vec<serde_json::Value> = Vec::new();
    for sid in full["standard_ids"].as_array().cloned().unwrap_or_default() {
        let Some(sid) = sid.as_str() else { continue };
        let Some(mut s) = crate::db::standards::get_standard_impl(conn, sid)? else {
            continue;
        };
        // v19 章节级虚拟条款（CH:<章号>）：与流水线同一取数路径，缺了章节行会判不出来
        if let Ok(ch) = crate::db::ontology::get_standard_chapters_conn(conn, sid) {
            s["chapters"] = ch;
        }
        standards.push(s);
    }
    let report_id = full["report_id"].as_str().unwrap_or("");
    let report = crate::db::reports::get_report_impl(conn, report_id)?
        .unwrap_or_else(|| serde_json::json!({ "test_items": [] }));
    let mappings = full["mappings"].as_array().cloned().unwrap_or_default();
    let checks = full["check_results"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let unmatched = full["unmatched"].clone();
    let rows = if checks.is_empty() {
        use crate::alignment::matrix::build_partial_matrix;
        build_partial_matrix(&mappings, &unmatched, &standards)
    } else {
        use crate::alignment::matrix::build_matrix;
        build_matrix(&standards, &report, &mappings, &checks, &unmatched, None)
    };
    Ok(rows)
}

/// 复核 + 重算 + 落库（**自身不开事务**，由命令层包裹；测试可直接调本函数）。
/// 返回 `{ updated, matrix }`：updated=0 表示该映射不存在 —— 此时矩阵一行都不许动，
/// 也不回传新矩阵（前端据此回滚乐观更新）。
#[allow(clippy::too_many_arguments)] // 与命令层同参（本仓 *_impl 的既有写法）
pub fn update_mapping_review_with_matrix_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    standard_id: &str,
    clause_id: &str,
    item_id: &str,
    status: &str,
    reviewer: Option<&str>,
    note: Option<&str>,
) -> Result<serde_json::Value, String> {
    let rows = update_mapping_review_impl(
        conn,
        alignment_id,
        standard_id,
        clause_id,
        item_id,
        status,
        reviewer,
        note,
    )?;
    if rows == 0 {
        return Ok(serde_json::json!({ "updated": 0, "matrix": [] }));
    }
    let matrix = recompute_matrix_impl(conn, alignment_id)?;
    save_matrix_impl(conn, alignment_id, &matrix)?;
    Ok(serde_json::json!({ "updated": rows, "matrix": matrix }))
}

/// 人工补充映射（UI 重设计 §5.3 阶段 D「➕ 补充映射」）：对未匹配的标准条款，
/// 手动指定一个**已存在**的报告检测项建立映射（match_type='manual'、review_status='confirmed'）。
///
/// 三处写入（同一事务，调用方负责包裹）：
///   1. mappings 表：插入映射
///   2. unmatched 表：删除该条款（side='standard'）—— 矩阵去重对同一条款保留**最严重**状态
///      （red>yellow>green>gray），若条款仍在 unmatched（mandatory 红）而新映射只是灰色
///      「待限值比对」，去重会保留红，补的映射被未匹配行盖住
///   3. checkpoint：把映射加进 state.mappings + 从 state.unmatched 移除该条款 —— 检验读的是
///      checkpoint 的 state.mappings（非 DB 表），不同步则「确认匹配，开始检验」续跑时新映射不被检验
///
/// 创建后重算矩阵并落库（结论只有一个产出口）。返回 `{ added, matrix }`：added=0 表示该映射已存在。
pub fn add_mapping_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    standard_id: &str,
    clause_id: &str,
    item_id: &str,
    reviewer: Option<&str>,
    note: Option<&str>,
) -> Result<serde_json::Value, String> {
    // 去重：同一 (standard, clause, item) 映射已存在则不重复建
    let existing: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM mappings WHERE alignment_id = ?1 AND standard_id = ?2 AND clause_id = ?3 AND item_id = ?4",
            rusqlite::params![alignment_id, standard_id, clause_id, item_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if existing > 0 {
        return Ok(serde_json::json!({ "added": 0, "matrix": [] }));
    }
    // reviewed_at 用 SQLite datetime('now')（UTC），与 schema 默认值一致（本模块不引 chrono）
    let reviewed_at: String = conn
        .query_row("SELECT datetime('now')", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let evidence =
        serde_json::json!({ "source": "manual", "note": note.unwrap_or("人工补充映射") });
    // 1. mappings 表
    conn.execute(
        "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, match_type, confidence, match_evidence, review_status, reviewer, reviewed_at, review_note)
         VALUES (?1,?2,?3,?4,'manual','high',?5,'confirmed',?6,?7,?8)",
        rusqlite::params![
            alignment_id,
            standard_id,
            clause_id,
            item_id,
            evidence.to_string(),
            reviewer,
            reviewed_at,
            note
        ],
    )
    .map_err(|e| e.to_string())?;
    // 2. unmatched 表：该条款已有人工映射 → 不再是「未匹配」
    conn.execute(
        "DELETE FROM unmatched WHERE alignment_id = ?1 AND side = 'standard' AND standard_id = ?2 AND ref_id = ?3",
        rusqlite::params![alignment_id, standard_id, clause_id],
    )
    .map_err(|e| e.to_string())?;
    // 3. checkpoint 同步（仅 phase=match_confirmed：匹配确认视图是唯一入口；
    //    验证已跑过后改 checkpoint 无意义，且可能干扰续跑）
    if let Some(state) = crate::alignment::checkpoint::load_pipeline_state(conn, alignment_id) {
        if state.is_alignment()
            && state.infer_phase() == crate::alignment::state::PHASE_MATCH_CONFIRMED
        {
            let mapping = serde_json::json!({
                "standard_ref": { "standard_id": standard_id, "clause_id": clause_id },
                "report_ref": { "item_id": item_id },
                "match_type": "manual",
                "similarity_score": serde_json::Value::Null,
                "confidence": "high",
                "match_evidence": evidence,
                "review": {
                    "status": "confirmed",
                    "reviewer": reviewer,
                    "reviewed_at": reviewed_at,
                    "note": note
                }
            });
            let mut updated = state;
            let mut arr = updated
                .mappings
                .as_ref()
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            arr.push(mapping);
            updated.mappings = Some(serde_json::Value::Array(arr));
            if let Some(unmatched) = updated.unmatched.as_ref() {
                if let Some(list) = unmatched
                    .get("standard_clauses_without_match")
                    .and_then(|v| v.as_array())
                {
                    let filtered: Vec<serde_json::Value> = list
                        .iter()
                        .filter(|u| {
                            !(u.get("standard_id").and_then(|v| v.as_str()) == Some(standard_id)
                                && u.get("clause_id").and_then(|v| v.as_str()) == Some(clause_id))
                        })
                        .cloned()
                        .collect();
                    let mut new_unmatched = unmatched.clone();
                    new_unmatched["standard_clauses_without_match"] =
                        serde_json::Value::Array(filtered);
                    updated.unmatched = Some(new_unmatched);
                }
            }
            crate::alignment::checkpoint::save_pipeline_state(conn, alignment_id, &updated)
                .map_err(|e| e.to_string())?;
        }
    }
    // 审计留痕（谁 / 何时 / 补了哪条映射）
    audit::record_for_session(
        conn,
        alignment_id,
        "mapping_add",
        serde_json::json!({
            "standard_id": standard_id,
            "clause_id": clause_id,
            "item_id": item_id,
            "reviewer": reviewer
        }),
    )?;
    // 重算矩阵并落库（结论只有一个产出口；输入取自本事务已改的 mappings / unmatched）
    let matrix = recompute_matrix_impl(conn, alignment_id)?;
    save_matrix_impl(conn, alignment_id, &matrix)?;
    Ok(serde_json::json!({ "added": 1, "matrix": matrix }))
}

/// 调整映射·移除（§5.3 阶段 D「✏️ 调整映射」的「合/移除」）：删一个 (条款, 检测项) 映射对。
/// 与 add_mapping 对称的三处同事务写入：
///   1. mappings 表删该对；
///   2. 该条款若已无其他映射 → 加回 unmatched（side='standard'），否则矩阵会漏掉这条未匹配；
///   3. checkpoint 同步（仅 phase=match_confirmed）：从 state.mappings 移除，条款无映射则加回 state.unmatched；
///   4. 审计 mapping_remove + 重算矩阵（结论只有一个产出口）。
pub fn remove_mapping_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    standard_id: &str,
    clause_id: &str,
    item_id: &str,
    reviewer: Option<&str>,
    note: Option<&str>,
) -> Result<serde_json::Value, String> {
    // 1. 删映射对（不存在则 no-op）
    let removed = conn
        .execute(
            "DELETE FROM mappings WHERE alignment_id = ?1 AND standard_id = ?2 AND clause_id = ?3 AND item_id = ?4",
            rusqlite::params![alignment_id, standard_id, clause_id, item_id],
        )
        .map_err(|e| e.to_string())?;
    if removed == 0 {
        return Ok(serde_json::json!({ "removed": 0, "matrix": [] }));
    }
    // 2. 该条款若已无其他映射 → 加回 unmatched（与 save_unmatched 同格式）
    let remaining: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM mappings WHERE alignment_id = ?1 AND standard_id = ?2 AND clause_id = ?3",
            rusqlite::params![alignment_id, standard_id, clause_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let reason = note.unwrap_or("人工移除映射后无匹配");
    if remaining == 0 {
        conn.execute(
            "INSERT OR REPLACE INTO unmatched (alignment_id, side, ref_id, standard_id, reason) VALUES (?1,'standard',?2,?3,?4)",
            rusqlite::params![alignment_id, clause_id, standard_id, reason],
        )
        .map_err(|e| e.to_string())?;
    }
    // 3. checkpoint 同步（仅 phase=match_confirmed：匹配确认视图是唯一入口）
    if let Some(state) = crate::alignment::checkpoint::load_pipeline_state(conn, alignment_id) {
        if state.is_alignment()
            && state.infer_phase() == crate::alignment::state::PHASE_MATCH_CONFIRMED
        {
            let mut updated = state;
            if let Some(arr) = updated.mappings.as_ref().and_then(|v| v.as_array()) {
                let filtered: Vec<serde_json::Value> = arr
                    .iter()
                    .filter(|m| {
                        !(m.get("standard_ref")
                            .and_then(|s| s.get("standard_id"))
                            .and_then(|v| v.as_str())
                            == Some(standard_id)
                            && m.get("standard_ref")
                                .and_then(|s| s.get("clause_id"))
                                .and_then(|v| v.as_str())
                                == Some(clause_id)
                            && m.get("report_ref")
                                .and_then(|s| s.get("item_id"))
                                .and_then(|v| v.as_str())
                                == Some(item_id))
                    })
                    .cloned()
                    .collect();
                updated.mappings = Some(serde_json::Value::Array(filtered));
            }
            if remaining == 0 {
                if let Some(unmatched) = updated.unmatched.as_ref() {
                    let mut new_unmatched = unmatched.clone();
                    let list = new_unmatched
                        .get("standard_clauses_without_match")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let exists = list.iter().any(|u| {
                        u.get("standard_id").and_then(|v| v.as_str()) == Some(standard_id)
                            && u.get("clause_id").and_then(|v| v.as_str()) == Some(clause_id)
                    });
                    if !exists {
                        let mut arr = list;
                        arr.push(serde_json::json!({
                            "standard_id": standard_id,
                            "clause_id": clause_id,
                            "reason": reason
                        }));
                        new_unmatched["standard_clauses_without_match"] =
                            serde_json::Value::Array(arr);
                        updated.unmatched = Some(new_unmatched);
                    }
                }
            }
            crate::alignment::checkpoint::save_pipeline_state(conn, alignment_id, &updated)
                .map_err(|e| e.to_string())?;
        }
    }
    // 4. 审计留痕（谁 / 何时 / 移除了哪条映射）
    audit::record_for_session(
        conn,
        alignment_id,
        "mapping_remove",
        serde_json::json!({
            "standard_id": standard_id,
            "clause_id": clause_id,
            "item_id": item_id,
            "reviewer": reviewer
        }),
    )?;
    // 5. 重算矩阵并落库
    let matrix = recompute_matrix_impl(conn, alignment_id)?;
    save_matrix_impl(conn, alignment_id, &matrix)?;
    Ok(serde_json::json!({ "removed": 1, "matrix": matrix }))
}

/// 调整映射·改配对（§5.3 阶段 D「✏️ 调整映射」的「改配对」）：把某条款从 old_item 改配到 new_item。
/// 原子「删旧对 + 加新对」单事务（避免两步调用中途失败留下不一致）：
///   1. 删 (条款, old_item)；若 (条款, new_item) 尚不存在则插入（已存在则只删旧，天然去重）；
///   2. checkpoint 同步（仅 phase=match_confirmed）：删旧 entry + 加新 entry（若新对不存在）；
///   3. 审计 mapping_change（from/to）+ 重算矩阵。
#[allow(clippy::too_many_arguments)]
pub fn change_mapping_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    standard_id: &str,
    clause_id: &str,
    old_item_id: &str,
    new_item_id: &str,
    reviewer: Option<&str>,
    note: Option<&str>,
) -> Result<serde_json::Value, String> {
    if old_item_id == new_item_id {
        return Ok(serde_json::json!({ "changed": 0, "matrix": [] }));
    }
    // 旧映射必须存在，否则 no-op
    let old_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM mappings WHERE alignment_id = ?1 AND standard_id = ?2 AND clause_id = ?3 AND item_id = ?4",
            rusqlite::params![alignment_id, standard_id, clause_id, old_item_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if old_exists == 0 {
        return Ok(serde_json::json!({ "changed": 0, "matrix": [] }));
    }
    let new_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM mappings WHERE alignment_id = ?1 AND standard_id = ?2 AND clause_id = ?3 AND item_id = ?4",
            rusqlite::params![alignment_id, standard_id, clause_id, new_item_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let reviewed_at: String = conn
        .query_row("SELECT datetime('now')", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let evidence = serde_json::json!({ "source": "manual", "note": note.unwrap_or("人工改配对") });
    // 1. 删旧对
    conn.execute(
        "DELETE FROM mappings WHERE alignment_id = ?1 AND standard_id = ?2 AND clause_id = ?3 AND item_id = ?4",
        rusqlite::params![alignment_id, standard_id, clause_id, old_item_id],
    )
    .map_err(|e| e.to_string())?;
    // 2. 加新对（若尚不存在）
    if new_exists == 0 {
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, match_type, confidence, match_evidence, review_status, reviewer, reviewed_at, review_note)
             VALUES (?1,?2,?3,?4,'manual','high',?5,'confirmed',?6,?7,?8)",
            rusqlite::params![
                alignment_id,
                standard_id,
                clause_id,
                new_item_id,
                evidence.to_string(),
                reviewer,
                reviewed_at,
                note
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    // 3. checkpoint 同步（仅 phase=match_confirmed）：删旧 entry + 加新 entry（若新对不存在）
    if let Some(state) = crate::alignment::checkpoint::load_pipeline_state(conn, alignment_id) {
        if state.is_alignment()
            && state.infer_phase() == crate::alignment::state::PHASE_MATCH_CONFIRMED
        {
            let mut updated = state;
            if let Some(arr) = updated.mappings.as_ref().and_then(|v| v.as_array()) {
                let filtered: Vec<serde_json::Value> = arr
                    .iter()
                    .filter(|m| {
                        !(m.get("standard_ref")
                            .and_then(|s| s.get("standard_id"))
                            .and_then(|v| v.as_str())
                            == Some(standard_id)
                            && m.get("standard_ref")
                                .and_then(|s| s.get("clause_id"))
                                .and_then(|v| v.as_str())
                                == Some(clause_id)
                            && m.get("report_ref")
                                .and_then(|s| s.get("item_id"))
                                .and_then(|v| v.as_str())
                                == Some(old_item_id))
                    })
                    .cloned()
                    .collect();
                let mut list = filtered;
                if new_exists == 0 {
                    list.push(serde_json::json!({
                        "standard_ref": { "standard_id": standard_id, "clause_id": clause_id },
                        "report_ref": { "item_id": new_item_id },
                        "match_type": "manual",
                        "similarity_score": serde_json::Value::Null,
                        "confidence": "high",
                        "match_evidence": evidence,
                        "review": {
                            "status": "confirmed",
                            "reviewer": reviewer,
                            "reviewed_at": reviewed_at,
                            "note": note
                        }
                    }));
                }
                updated.mappings = Some(serde_json::Value::Array(list));
            }
            crate::alignment::checkpoint::save_pipeline_state(conn, alignment_id, &updated)
                .map_err(|e| e.to_string())?;
        }
    }
    // 4. 审计留痕（改配对 from/to）
    audit::record_for_session(
        conn,
        alignment_id,
        "mapping_change",
        serde_json::json!({
            "standard_id": standard_id,
            "clause_id": clause_id,
            "from_item": old_item_id,
            "to_item": new_item_id,
            "reviewer": reviewer
        }),
    )?;
    // 5. 重算矩阵并落库
    let matrix = recompute_matrix_impl(conn, alignment_id)?;
    save_matrix_impl(conn, alignment_id, &matrix)?;
    Ok(serde_json::json!({ "changed": 1, "matrix": matrix }))
}

/// 注意：本函数**自身不开事务**，由调用方（`save_unmatched` 命令 / `persist_pipeline_result_impl`）
/// 负责包裹 —— 它同时对齐流水线的内部调用，重复 BEGIN 会直接报错。
pub fn save_unmatched_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    unmatched: serde_json::Value,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM unmatched WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    if let Some(arr) = unmatched
        .get("standard_clauses_without_match")
        .and_then(|v| v.as_array())
    {
        for u in arr {
            conn.execute(
                "INSERT OR REPLACE INTO unmatched (alignment_id, side, ref_id, standard_id, reason, covered_by_reference) VALUES (?1,'standard',?2,?3,?4,?5)",
                rusqlite::params![alignment_id, u["clause_id"].as_str().unwrap_or(""), u.get("standard_id").and_then(|v| v.as_str()), u.get("reason").and_then(|v| v.as_str()), u.get("covered_by_reference").and_then(|v| v.as_str())],
            ).map_err(|e| e.to_string())?;
        }
    }
    if let Some(arr) = unmatched
        .get("report_items_without_match")
        .and_then(|v| v.as_array())
    {
        for u in arr {
            conn.execute(
                "INSERT OR REPLACE INTO unmatched (alignment_id, side, ref_id, standard_id, reason) VALUES (?1,'report',?2,NULL,?3)",
                rusqlite::params![alignment_id, u["item_id"].as_str().unwrap_or(""), u.get("reason").and_then(|v| v.as_str())],
            ).map_err(|e| e.to_string())?;
        }
    }
    // chapter_gates：章节级门控审计（v15 层级对齐；side='chapter'，ref_id=chapter_id）
    if let Some(arr) = unmatched.get("chapter_gates").and_then(|v| v.as_array()) {
        for u in arr {
            conn.execute(
                "INSERT OR REPLACE INTO unmatched (alignment_id, side, ref_id, standard_id, reason) VALUES (?1,'chapter',?2,?3,?4)",
                rusqlite::params![alignment_id, u["chapter_id"].as_str().unwrap_or(""), u.get("standard_id").and_then(|v| v.as_str()), u.get("reason").and_then(|v| v.as_str())],
            ).map_err(|e| e.to_string())?;
        }
    }
    // detail 只放三侧计数（正文与 reason 文字不入审计表：它会跟着导出扩大外发面）
    let count = |key: &str| {
        unmatched
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0)
    };
    audit::record_for_session(
        conn,
        alignment_id,
        "unmatched_save",
        serde_json::json!({
            "standard_clauses": count("standard_clauses_without_match"),
            "report_items": count("report_items_without_match"),
            "chapter_gates": count("chapter_gates"),
        }),
    )?;
    Ok(())
}

/// 注意：本函数**自身不开事务**，由调用方（`save_matrix` 命令 / `update_mapping_review_with_matrix_impl`）
/// 负责包裹 —— 复核重算要在同一事务里改映射 + 重写矩阵 + 记审计，拆开就不再是原子的。
pub fn save_matrix_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    rows: &[serde_json::Value],
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM matrix_rows WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    for (i, r) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO matrix_rows (alignment_id, row_index, standard, item, requirement_type, status, reason, category)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            rusqlite::params![
                alignment_id, i as i32,
                r["standard"].as_str().unwrap_or(""),
                r["item"].as_str().unwrap_or(""),
                r.get("requirement_type").and_then(|v| v.as_str()),
                r["status"].as_str().unwrap_or(""),
                r.get("reason").and_then(|v| v.as_str()),
                r.get("category").and_then(|v| v.as_str()),
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    audit::record_for_session(
        conn,
        alignment_id,
        "matrix_save",
        serde_json::json!({ "count": rows.len() }),
    )?;
    Ok(())
}

/// 持久化完整对齐结果（事务包装，WP-01 / C1）。
/// 七段写入（会话 / 标准关联 / 映射 / 未匹配 / 检查结果 / 检验方案 / 矩阵 / 证据链）
/// 必须整体一个事务：任一段失败即全部回滚，不留「旧数据已删、新数据写一半」的半套对齐结果。
pub fn persist_pipeline_result(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    result: &serde_json::Value,
) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
    persist_pipeline_result_impl(&tx, alignment_id, result)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))
}

/// 持久化完整对齐结果（conn 版，对齐流水线用；移植前端 persistPipelineResult）。
/// 标准/报告导入时已入库，此处只持久化会话 + 映射 + 未匹配 + 检查结果 + 矩阵 + 证据链 + 检验方案。
/// **本函数自身不开事务**，由 `persist_pipeline_result` 包装负责（测试可直接调本函数）。
pub fn persist_pipeline_result_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    result: &serde_json::Value,
) -> Result<(), String> {
    let session = &result["session"];
    let report = &result["report"];
    let standards = &result["standards"];

    // 1. 会话（report_id 兼容 report_no）
    let raw_report_id = report
        .get("report_id")
        .or_else(|| report.get("report_no"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let report_id = conn
        .query_row(
            "SELECT report_id FROM reports WHERE report_id = ?1 OR report_no = ?1 LIMIT 1",
            rusqlite::params![raw_report_id],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| raw_report_id.to_string());
    // 真 upsert：INSERT OR REPLACE 的「先删后插」会先级联删除 mappings/check_results/
    // evidence_chains，而下方子表仅在 JSON 非空时才重写——JSON 为空时旧数据被删且不恢复
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM sessions WHERE alignment_id=?1",
            [alignment_id],
            |_| Ok(()),
        )
        .is_ok();
    let params = rusqlite::params![
        alignment_id,
        report_id,
        session["alignment_session"]["engine_version"].as_str(),
        session["alignment_session"]["status"]
            .as_str()
            .unwrap_or("completed"),
        session["alignment_session"]["operator"].as_str(),
        session
            .get("output")
            .and_then(|o| o.get("summary"))
            .and_then(|v| serde_json::to_string(v).ok()),
    ];
    if exists {
        conn.execute(
            "UPDATE sessions SET report_id=?2, engine_version=?3, status=?4, operator=?5, summary=?6 WHERE alignment_id=?1",
            params,
        )
    } else {
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, engine_version, status, operator, summary) VALUES (?1,?2,?3,?4,?5,?6)",
            params,
        )
    }
    .map_err(|e| e.to_string())?;
    // WP-05：流水线落库与归因快照同一事务 —— 结论和「谁产出的」必须同生同灭
    record_llm_attribution(conn, alignment_id)?;
    conn.execute(
        "DELETE FROM session_standards WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    if let Some(arr) = standards.as_array() {
        for s in arr {
            if let Some(sid) = s.get("standard_id").and_then(|v| v.as_str()) {
                conn.execute("INSERT OR IGNORE INTO session_standards (alignment_id, standard_id) VALUES (?1,?2)", rusqlite::params![alignment_id, sid]).map_err(|e| e.to_string())?;
            }
        }
    }

    // 2. 映射
    let mappings = session["mapping_layer"]["mappings"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !mappings.is_empty() {
        conn.execute(
            "DELETE FROM mappings WHERE alignment_id = ?1",
            rusqlite::params![alignment_id],
        )
        .map_err(|e| e.to_string())?;
        for m in &mappings {
            let std_ref = &m["standard_ref"];
            let rpt_ref = &m["report_ref"];
            conn.execute(
                "INSERT OR REPLACE INTO mappings (alignment_id, standard_id, clause_id, item_id, match_type, similarity_score, confidence, match_evidence, review_status, reviewer, reviewed_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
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
    }

    // 3. 未匹配
    if let Some(unmatched) = session
        .get("mapping_layer")
        .and_then(|v| v.get("unmatched"))
    {
        if !unmatched.is_null() {
            save_unmatched_impl(conn, alignment_id, unmatched.clone())?;
        }
    }

    // 4. 检查结果
    if let Some(checks) = session["verification"]["report_to_standard"]["checks"].as_array() {
        if !checks.is_empty() {
            conn.execute(
                "DELETE FROM check_results WHERE alignment_id = ?1",
                rusqlite::params![alignment_id],
            )
            .map_err(|e| e.to_string())?;
            for c in checks {
                conn.execute(
                    "INSERT OR REPLACE INTO check_results (alignment_id, mapping_key, check_type, result, borderline, numeric_warning, measured, \"limit\", note, standard_ref, report_ref) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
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
        }
    }

    // 5. 检验方案（复用 checkpoints 表，checkpoint_ns='check_plans'）
    if let Some(plans) = session.get("check_plans").and_then(|v| v.as_array()) {
        if !plans.is_empty() {
            let json = serde_json::to_string(plans).map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT OR REPLACE INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, parent_id, \"values\", pending_writes, metadata) VALUES (?1,'check_plans','0',NULL,?2,NULL,NULL)",
                rusqlite::params![alignment_id, json],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    // 6. 红绿灯矩阵
    if let Some(matrix) = session["output"]["traffic_light_matrix"].as_array() {
        if !matrix.is_empty() {
            conn.execute(
                "DELETE FROM matrix_rows WHERE alignment_id = ?1",
                rusqlite::params![alignment_id],
            )
            .map_err(|e| e.to_string())?;
            for (i, r) in matrix.iter().enumerate() {
                conn.execute(
                    "INSERT INTO matrix_rows (alignment_id, row_index, standard, item, requirement_type, status, reason) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    rusqlite::params![
                        alignment_id, i as i32,
                        r["standard"].as_str().unwrap_or(""),
                        r["item"].as_str().unwrap_or(""),
                        r.get("requirement_type").and_then(|v| v.as_str()),
                        r["status"].as_str().unwrap_or(""),
                        r.get("reason").and_then(|v| v.as_str()),
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }

    // 7. 证据链
    if let Some(chains) = session["output"]["evidence_chains"].as_array() {
        if !chains.is_empty() {
            conn.execute(
                "DELETE FROM evidence_chains WHERE alignment_id = ?1",
                rusqlite::params![alignment_id],
            )
            .map_err(|e| e.to_string())?;
            for c in chains {
                conn.execute(
                    "INSERT OR REPLACE INTO evidence_chains (alignment_id, ev_id, clause, report_item, finding, standard_location, report_location) VALUES (?1,?2,?3,?4,?5,?6,?7)",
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
        }
    }

    // WP-38：一次流水线落库一条审计（各段计数），与七段写入同事务
    let cnt = |v: Option<&Vec<serde_json::Value>>| v.map(|a| a.len()).unwrap_or(0);
    audit::record_for_session(
        conn,
        alignment_id,
        "pipeline_result",
        serde_json::json!({
            "standards": cnt(standards.as_array()),
            "mappings": mappings.len(),
            "checks": cnt(session["verification"]["report_to_standard"]["checks"].as_array()),
            "matrix": cnt(session["output"]["traffic_light_matrix"].as_array()),
            "evidence": cnt(session["output"]["evidence_chains"].as_array()),
            "check_plans": cnt(session.get("check_plans").and_then(|v| v.as_array())),
        }),
    )?;
    // WP-39：流水线七段写入完成后取一条快照（与业务写入同事务）
    snapshot::record_snapshot(conn, alignment_id)?;

    Ok(())
}

/// 数据健康总览（UI 重设计 §6.3）：让「数据层每一步进展」在顶层可见。
/// 单一 DB 命令聚合四个指标（DB 是唯一事实源，前端只展示、不各自算，避免口径漂移）：
///   - 标准库 N 个（M 个本体完整：`clause_onto_status='done'`，见 clause_onto 终检）
///   - 报告库 K 个（J 个已对齐：有至少一个对齐会话，DISTINCT report_id）
///   - 待复核 X 条（`mappings.review_status='pending'`，跨所有会话）
///   - 导入失败 Y 个（`import_jobs.status='failed'`）
#[derive(Debug, Clone, serde::Serialize)]
pub struct DataHealth {
    pub standards: i64,
    pub standards_ontology_done: i64,
    pub reports: i64,
    pub reports_aligned: i64,
    pub pending_reviews: i64,
    pub import_failed: i64,
}

pub fn data_health_impl(conn: &rusqlite::Connection) -> Result<DataHealth, String> {
    let count = |sql: &str| -> Result<i64, String> {
        conn.query_row(sql, [], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())
    };
    Ok(DataHealth {
        standards: count("SELECT COUNT(*) FROM standards")?,
        standards_ontology_done: count(
            "SELECT COUNT(*) FROM standards WHERE clause_onto_status='done'",
        )?,
        reports: count("SELECT COUNT(*) FROM reports")?,
        reports_aligned: count("SELECT COUNT(DISTINCT report_id) FROM sessions WHERE deleted_at IS NULL")?,
        // 待复核同样要排除软删除会话：mappings 随会话原地保留，不 join 过滤的话
        // 删掉一个有待复核条目的会话后，健康面板的「待复核 X 条」不会降（口径不一致）
        pending_reviews: count(
            "SELECT COUNT(*) FROM mappings m JOIN sessions s ON s.alignment_id = m.alignment_id WHERE m.review_status='pending' AND s.deleted_at IS NULL",
        )?,
        import_failed: count("SELECT COUNT(*) FROM import_jobs WHERE status='failed'")?,
    })
}

pub fn get_session_full_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
) -> Result<Option<serde_json::Value>, String> {
    // 软删除会话按「不存在」处理（deleted_at 打标 = 对用户已删）：详情读取与流水线
    // 输入加载都走本函数，故撤销前既看不到也跑不动，不会复活成活跃会话。
    let session: Option<String> = conn
        .query_row(
            "SELECT json_object('alignment_id', s.alignment_id, 'report_id', s.report_id, 'status', s.status, 'created_at', s.created_at, 'engine_version', s.engine_version, 'operator', s.operator, 'summary', s.summary,
                 -- WP-05 归因快照：会话详情据此显示「由 model=X · temp=0 · prompt=vN · 本地|远端:host 产出」
                 'llm_model', s.llm_model, 'llm_temperature', s.llm_temperature, 'llm_seed', s.llm_seed,
                 'prompt_version', s.prompt_version, 'llm_endpoint_class', s.llm_endpoint_class) FROM sessions s WHERE s.alignment_id = ?1 AND s.deleted_at IS NULL",
            rusqlite::params![alignment_id],
            |row| row.get(0),
        )
        .ok();
    let Some(session) = session else {
        return Ok(None);
    };
    let mut result: serde_json::Value =
        serde_json::from_str::<serde_json::Value>(&session).map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT standard_id FROM session_standards WHERE alignment_id = ?1")
        .map_err(|e| e.to_string())?;
    let standard_ids: Vec<String> = stmt
        .query_map(rusqlite::params![alignment_id], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    result
        .as_object_mut()
        .unwrap()
        .insert("standard_ids".into(), serde_json::json!(standard_ids));

    let mut stmt = conn.prepare("SELECT standard_id, clause_id, item_id, match_type, similarity_score, confidence, match_evidence, review_status, reviewer, reviewed_at, review_note FROM mappings WHERE alignment_id = ?1").map_err(|e| e.to_string())?;
    let mappings: Vec<serde_json::Value> = stmt.query_map(rusqlite::params![alignment_id], |row| {
        Ok(serde_json::json!({
            "standard_ref": {"standard_id": row.get::<_, String>(0)?, "clause_id": row.get::<_, String>(1)?},
            "report_ref": {"item_id": row.get::<_, String>(2)?},
            "match_type": row.get::<_, Option<String>>(3)?,
            "similarity_score": row.get::<_, Option<f64>>(4)?,
            "confidence": row.get::<_, Option<String>>(5)?,
            "match_evidence": row.get::<_, Option<String>>(6)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
            "review": {"status": row.get::<_, Option<String>>(7)?, "reviewer": row.get::<_, Option<String>>(8)?, "reviewed_at": row.get::<_, Option<String>>(9)?, "note": row.get::<_, Option<String>>(10)?},
        }))
    }).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    result
        .as_object_mut()
        .unwrap()
        .insert("mappings".into(), serde_json::json!(mappings));

    let mut stmt = conn.prepare("SELECT mapping_key, check_type, result, borderline, numeric_warning, measured, \"limit\", note, standard_ref, report_ref FROM check_results WHERE alignment_id = ?1").map_err(|e| e.to_string())?;
    let checks: Vec<serde_json::Value> = stmt.query_map(rusqlite::params![alignment_id], |row| {
        Ok(serde_json::json!({
            "mapping_key": row.get::<_, Option<String>>(0)?,
            "check_type": row.get::<_, String>(1)?,
            "result": row.get::<_, String>(2)?,
            "borderline": row.get::<_, i32>(3)? != 0,
            "numeric_warning": row.get::<_, i32>(4)? != 0,
            "measured": row.get::<_, Option<String>>(5)?.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()),
            "limit": row.get::<_, Option<String>>(6)?,
            "note": row.get::<_, Option<String>>(7)?,
            "standard_ref": row.get::<_, Option<String>>(8)?,
            "report_ref": row.get::<_, Option<String>>(9)?,
        }))
    }).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    result
        .as_object_mut()
        .unwrap()
        .insert("check_results".into(), serde_json::json!(checks));

    let mut stmt = conn.prepare("SELECT standard, item, requirement_type, status, reason, category FROM matrix_rows WHERE alignment_id = ?1 ORDER BY row_index").map_err(|e| e.to_string())?;
    let matrix: Vec<serde_json::Value> = stmt
        .query_map(rusqlite::params![alignment_id], |row| {
            Ok(serde_json::json!({
                "standard": row.get::<_, String>(0)?,
                "item": row.get::<_, String>(1)?,
                "requirement_type": row.get::<_, Option<String>>(2)?,
                "status": row.get::<_, String>(3)?,
                "reason": row.get::<_, Option<String>>(4)?,
                "category": row.get::<_, Option<String>>(5)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    result
        .as_object_mut()
        .unwrap()
        .insert("matrix".into(), serde_json::json!(matrix));

    // unmatched（此前未返回，会话重载后未匹配项丢失）：side=standard|report|chapter
    let mut stmt = conn
        .prepare("SELECT side, ref_id, standard_id, reason, covered_by_reference FROM unmatched WHERE alignment_id = ?1")
        .map_err(|e| e.to_string())?;
    let unmatched_rows: Vec<serde_json::Value> = stmt
        .query_map(rusqlite::params![alignment_id], |row| {
            Ok(serde_json::json!({
                "side": row.get::<_, String>(0)?,
                "ref_id": row.get::<_, String>(1)?,
                "standard_id": row.get::<_, Option<String>>(2)?,
                "reason": row.get::<_, Option<String>>(3)?,
                "covered_by_reference": row.get::<_, Option<String>>(4)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut unmatched = serde_json::json!({
        "standard_clauses_without_match": [],
        "report_items_without_match": [],
        "chapter_gates": []
    });
    for u in &unmatched_rows {
        let side = u["side"].as_str().unwrap_or("");
        let entry = match side {
            "standard" => {
                let mut e = serde_json::json!({
                    "clause_id": u["ref_id"],
                    "standard_id": u["standard_id"],
                    "reason": u["reason"]
                });
                // 引用覆盖字段只在真有值时带上（与流水线内存态同形：矩阵据此判灰灯，缺了会误报红）
                if !u["covered_by_reference"].is_null() {
                    e["covered_by_reference"] = u["covered_by_reference"].clone();
                }
                e
            }
            "report" => serde_json::json!({
                "item_id": u["ref_id"],
                "reason": u["reason"]
            }),
            "chapter" => serde_json::json!({
                "chapter_id": u["ref_id"],
                "standard_id": u["standard_id"],
                "reason": u["reason"]
            }),
            _ => continue,
        };
        let arr_key = match side {
            "standard" => "standard_clauses_without_match",
            "report" => "report_items_without_match",
            _ => "chapter_gates",
        };
        unmatched[arr_key].as_array_mut().unwrap().push(entry);
    }
    result
        .as_object_mut()
        .unwrap()
        .insert("unmatched".into(), unmatched);

    // evidence_chains（此前未返回，会话重载后证据链丢失）
    let mut stmt = conn.prepare("SELECT ev_id, clause, report_item, finding, standard_location, report_location FROM evidence_chains WHERE alignment_id = ?1").map_err(|e| e.to_string())?;
    let chains: Vec<serde_json::Value> = stmt
        .query_map(rusqlite::params![alignment_id], |row| {
            Ok(serde_json::json!({
                "ev_id": row.get::<_, String>(0)?,
                "clause": row.get::<_, Option<String>>(1)?,
                "report_item": row.get::<_, Option<String>>(2)?,
                "finding": row.get::<_, Option<String>>(3)?,
                "standard_location": row.get::<_, Option<String>>(4)?,
                "report_location": row.get::<_, Option<String>>(5)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    result
        .as_object_mut()
        .unwrap()
        .insert("evidence_chains".into(), serde_json::json!(chains));

    // 送签留痕（审计发现 4 · 产品决策 2026-11-21）：最近一次 session_signed 随详情返回，
    // 摘要带 / 导出预览 / 打印页脚三处签字状态据此同源（无则 null）。
    result.as_object_mut().unwrap().insert(
        "signature".into(),
        latest_signature_impl(conn, alignment_id),
    );

    Ok(Some(result))
}

// ============================================================================
// 送签 · 自签留痕（审计发现 4 · 产品决策 2026-11-21）
// ----------------------------------------------------------------------------
// 单人操作软件：送签是标准环节，可由操作人本人自签，留痕即达标。
// 签字不落新表、不加 schema 迁移：留痕 = 向追加式 audit_log（v51 哈希链）
// 追加一条 `session_signed` 事件，禁改禁删、改动可检出，与其它 WP-38 埋点同源。
// 后续接入批签中心 API 时，只替换 sign_session_impl 的签署来源（detail.method
// 改记 "batch_api"），流程与留痕形状不变。
// ============================================================================

/// 送签：向 audit_log 追加 session_signed 事件。不可撤回；再签 = 追加新留痕。
pub fn sign_session_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
    signer: Option<&str>,
) -> Result<serde_json::Value, String> {
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM sessions WHERE alignment_id = ?1 AND deleted_at IS NULL",
            [alignment_id],
            |_| Ok(()),
        )
        .is_ok();
    if !exists {
        return Err(format!("会话不存在或已删除，无法送签：{alignment_id}"));
    }
    // 结论规模摘要（只放计数，红线 R-I8：审计 detail 不放正文）
    let mut stmt = conn
        .prepare("SELECT status, COUNT(*) FROM matrix_rows WHERE alignment_id = ?1 GROUP BY status")
        .map_err(|e| e.to_string())?;
    let counts: serde_json::Map<String, serde_json::Value> = stmt
        .query_map([alignment_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(k, v)| (k, serde_json::json!(v)))
        .collect();
    // 签署人：弹窗填写优先，缺省回退会话 operator（自声明身份，与 WP-38 口径一致）
    let actor = signer
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| audit::actor_of(conn, alignment_id));
    audit::record(
        conn,
        &audit::session_event(
            actor.clone(),
            "session_signed",
            alignment_id,
            serde_json::json!({
                "method": "self", // 本人自签；批签中心接入后改记 "batch_api"
                "result": serde_json::Value::Object(counts),
            }),
        ),
    )?;
    let audit_id: i64 = conn
        .query_row(
            "SELECT id FROM audit_log ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let ts: String = conn
        .query_row("SELECT ts FROM audit_log WHERE id = ?1", [audit_id], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "audit_id": audit_id, "ts": ts, "actor": actor }))
}

/// 最近一次送签留痕（无则 null）。命令版：供前端单独刷新签字状态。
pub fn latest_signature_impl(conn: &rusqlite::Connection, alignment_id: &str) -> serde_json::Value {
    // 在 Rust 侧拼形而非 SQL json_object：detail 列是 TEXT，交给 SQLite 会被当字符串而非解析成对象
    conn.query_row(
        "SELECT id, ts, actor, detail
         FROM audit_log WHERE entity='sessions' AND entity_id=?1 AND action='session_signed'
         ORDER BY id DESC LIMIT 1",
        [alignment_id],
        |r| {
            let detail: String = r.get(3)?;
            Ok(serde_json::json!({
                "audit_id": r.get::<_, i64>(0)?,
                "ts": r.get::<_, String>(1)?,
                "actor": r.get::<_, Option<String>>(2)?,
                "detail": serde_json::from_str::<serde_json::Value>(&detail)
                    .unwrap_or(serde_json::Value::String(detail)),
            }))
        },
    )
    .unwrap_or(serde_json::Value::Null)
}

/// 软删除核心逻辑（conn 版，供测试复用）：桌面规范（HIG：Cmd+Z 是用户的安全网）下
/// 删除只打标 `deleted_at`，子表与检查点原地保留 —— 撤销（`restore_session_impl`）才能
/// 原样恢复。代价是过滤责任转移到读取侧：列表 / 详情 / 统计 / 续跑入口一律按 deleted_at
/// 过滤或拒绝（见 `list_sessions`、`get_session_full_impl`、`data_health_impl`、
/// `alignment::pipeline::run_pipeline_inner`）。
pub fn delete_session_impl(conn: &rusqlite::Connection, alignment_id: &str) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
    // 删除事件必须在删除之前记：actor 取自该行，行没了就查不到是谁的会话被删了
    audit::record_for_session(&tx, alignment_id, "session_delete", serde_json::json!({}))?;
    tx.execute(
        "UPDATE sessions SET deleted_at = datetime('now') WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))
}

/// 撤销删除核心逻辑（conn 版，供测试复用）：清除软删除标记，会话连同全部子表数据
/// 原样回到列表。
///
/// 只撤销「确实处于软删除状态」的行：
///   - 行不存在（如其后删报告时被硬级联删除）→ 报错，前端据此提示而不是静默假成功；
///   - 行存在但未被删除 → 幂等空操作，且不写审计（否则留下一条 actor 为 NULL 的伪事件）。
pub fn restore_session_impl(conn: &rusqlite::Connection, alignment_id: &str) -> Result<(), String> {
    use rusqlite::OptionalExtension;
    match conn
        .query_row(
            "SELECT deleted_at FROM sessions WHERE alignment_id = ?1",
            rusqlite::params![alignment_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
    {
        None => {
            return Err(format!(
                "会话 {alignment_id} 已不存在（可能已随报告一并彻底删除），无法撤销删除"
            ))
        }
        // 未被删除：撤销是幂等空操作，不写审计
        Some(None) => return Ok(()),
        Some(Some(_)) => {}
    }
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
    audit::record_for_session(&tx, alignment_id, "session_restore", serde_json::json!({}))?;
    tx.execute(
        "UPDATE sessions SET deleted_at = NULL WHERE alignment_id = ?1 AND deleted_at IS NOT NULL",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))
}

/// 软删除会话的保留期（天）。与系统废纸篓同一约定：toast 里的撤销是秒级窗口，
/// 保留期是月级兜底 —— 两者都要有，缺后者等于数据库只增不减。
pub const SOFT_DELETE_RETENTION_DAYS: i64 = 30;

/// 物理清理保留期外的软删除会话，返回清理条数（启动期调用，见 `lib.rs::run` 的启动块）。
///
/// 软删除把「删行」换成「打标」，子表与检查点原地保留；没有回收路径的话，已删会话的检查点
/// 会长期躺在 `checkpoints` 里，库也只会变大。删除顺序照 `reports::delete_report_impl`：
/// 无 FK 约束的派生数据必须在删 `sessions` 行之前清（子查询/关联依赖该行尚存），
/// mappings 等子表由 `ON DELETE CASCADE` 带走；审计先记 `session_purge` 再删行。
pub fn purge_deleted_sessions_impl(
    conn: &rusqlite::Connection,
    keep_days: i64,
) -> Result<usize, String> {
    let ids: Vec<String> = conn
        .prepare(
            "SELECT alignment_id FROM sessions
             WHERE deleted_at IS NOT NULL AND deleted_at <= datetime('now', ?1)",
        )
        .map_err(|e| e.to_string())?
        .query_map(rusqlite::params![format!("-{keep_days} days")], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if ids.is_empty() {
        return Ok(0);
    }
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
    for id in &ids {
        audit::record_for_session(
            &tx,
            id,
            "session_purge",
            serde_json::json!({ "keep_days": keep_days }),
        )?;
        for sql in [
            "DELETE FROM checkpoints WHERE thread_id = ?1",
            "DELETE FROM scope_diff_log WHERE session_id = ?1",
            "DELETE FROM review_provenance WHERE alignment_id = ?1",
        ] {
            tx.execute(sql, rusqlite::params![id])
                .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "DELETE FROM sessions WHERE alignment_id = ?1",
            rusqlite::params![id],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    eprintln!(
        "[TraceLink] 软删除会话超过保留期（{} 天），已物理清理 {} 条",
        keep_days,
        ids.len()
    );
    Ok(ids.len())
}

#[allow(clippy::too_many_arguments)]
pub fn save_session_impl(
    conn: &mut rusqlite::Connection,

    alignment_id: &str,
    report_id: &str,
    engine_version: Option<&str>,
    status: Option<&str>,
    operator: Option<&str>,
    summary: Option<&serde_json::Value>,
    standard_ids: &[String],
) -> Result<String, String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
    // 兼容前端传 report_no 的情况：若按 report_id 查不到但匹配某报告的 report_no，解析为真实 report_id
    // （TraceView 导入的报告 report_id 为 RPT- 派生 ID，与 report_no 不同）
    let report_id = report_id.to_string();
    let report_id = conn
        .query_row(
            "SELECT report_id FROM reports WHERE report_id = ?1 OR report_no = ?1 LIMIT 1",
            rusqlite::params![report_id],
            |r| r.get::<_, String>(0),
        )
        .map_err(|_| {
            format!(
                "报告不存在，无法创建对齐会话（report_id/report_no={}）",
                report_id
            )
        })?;
    // 真 upsert：INSERT OR REPLACE 的「先删后插」会触发 mappings/check_results/
    // evidence_chains 的 ON DELETE CASCADE，静默清空已存在会话的全部对齐数据
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM sessions WHERE alignment_id=?1",
            [alignment_id],
            |_| Ok(()),
        )
        .is_ok();
    let params = rusqlite::params![
        alignment_id,
        report_id,
        engine_version,
        status.unwrap_or("running"),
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
    record_llm_attribution(conn, alignment_id)?;
    conn.execute(
        "DELETE FROM session_standards WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
    .map_err(|e| e.to_string())?;
    for sid in standard_ids {
        conn.execute(
            "INSERT OR IGNORE INTO session_standards (alignment_id, standard_id) VALUES (?1, ?2)",
            rusqlite::params![alignment_id, sid],
        )
        .map_err(|e| e.to_string())?;
    }
    // WP-38：与上面的业务写入同事务留痕（detail 只放规模与迁移，不放正文）
    audit::record_for_session(
        conn,
        alignment_id,
        "session_save",
        serde_json::json!({ "creates": !exists, "standard_count": standard_ids.len() }),
    )?;
    // WP-39：结论快照与业务写入同事务（直接改结论表可被 verify_integrity 检出）
    snapshot::record_snapshot(conn, alignment_id)?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(alignment_id.to_string())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn save_mappings_impl(
    db: &crate::db::DbState,
    alignment_id: String,
    mappings: Vec<serde_json::Value>,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
    let conn: &rusqlite::Connection = &tx;
    conn.execute(
        "DELETE FROM mappings WHERE alignment_id = ?1",
        rusqlite::params![alignment_id],
    )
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

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn save_check_results_impl(
    db: &crate::db::DbState,
    alignment_id: String,
    checks: Vec<serde_json::Value>,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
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

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn save_evidence_chains_impl(
    db: &crate::db::DbState,
    alignment_id: String,
    chains: Vec<serde_json::Value>,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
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

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn list_sessions_impl(db: &crate::db::DbState) -> Result<Vec<serde_json::Value>, String> {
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
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn get_data_health_impl(db: &crate::db::DbState) -> Result<DataHealth, String> {
    let conn = db.lock();
    data_health_impl(&conn)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn update_session_status_impl(
    db: &crate::db::DbState,
    alignment_id: String,
    status: String,
) -> Result<(), String> {
    let guard = db.lock();
    let tx = guard
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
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

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn sign_session_cmd_impl(
    db: &crate::db::DbState,
    alignment_id: String,
    signer: Option<String>,
) -> Result<serde_json::Value, String> {
    let guard = db.lock();
    let tx = guard
        .unchecked_transaction()
        .map_err(|e| format!("开启事务失败：{e}"))?;
    let out = sign_session_impl(&tx, &alignment_id, signer.as_deref())?;
    tx.commit().map_err(|e| format!("提交事务失败：{e}"))?;
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/sessions.rs → impl）----
pub fn latest_session_signature_impl(
    db: &crate::db::DbState,
    alignment_id: String,
) -> Result<serde_json::Value, String> {
    let conn = db.lock();
    Ok(latest_signature_impl(&conn, &alignment_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;
    use serde_json::json;

    fn setup() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id) VALUES ('a1','r1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_standards (alignment_id, standard_id) VALUES ('a1','s1')",
            [],
        )
        .unwrap();
        conn
    }

    /// 送签（审计发现 4 · 产品决策 2026-11-21）：本人自签 = 追加一条 session_signed 审计，
    /// 读回取最新。钉住：① 签署人自声明口径；② 结论计数随留痕落库（只计数不放正文）；
    /// ③ 再签 = 追加不覆盖，链仍完整；④ 未送签读回 null；⑤ 不存在/已软删会话送签报错。
    #[test]
    fn sign_session_appends_audit_and_reads_back() {
        let conn = setup();
        conn.execute(
            "INSERT INTO matrix_rows (alignment_id, row_index, standard, item, status)
             VALUES ('a1',0,'GB/T 1','4.1','green'),('a1',1,'GB/T 1','7.2','red')",
            [],
        )
        .unwrap();
        let res = sign_session_impl(&conn, "a1", Some("张三")).unwrap();
        assert_eq!(res["actor"], "张三", "指定签署人时 actor 应为签署人");
        assert!(res["audit_id"].is_i64() && res["ts"].is_string());

        let sig = latest_signature_impl(&conn, "a1");
        assert_eq!(sig["actor"], "张三");
        assert_eq!(sig["detail"]["method"], "self");
        assert_eq!(sig["detail"]["result"]["green"], 1, "结论计数应随留痕落库");
        assert_eq!(sig["detail"]["result"]["red"], 1);

        // 再签 = 追加：未填签署人时回退会话 operator（自声明身份，与 WP-38 口径一致）
        conn.execute(
            "UPDATE sessions SET operator='李四' WHERE alignment_id='a1'",
            [],
        )
        .unwrap();
        sign_session_impl(&conn, "a1", None).unwrap();
        assert_eq!(
            latest_signature_impl(&conn, "a1")["actor"],
            "李四",
            "读回必须取最新一条"
        );
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action='session_signed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2, "再签应追加而非覆盖");
        assert_eq!(
            audit::verify_chain(&conn).unwrap(),
            audit::ChainStatus::Intact { rows: 2 },
            "送签留痕与其它 WP-38 埋点同链，链必须完整"
        );

        // 未送签会话读回 null（不得凭空造签字）
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id) VALUES ('a2','r1')",
            [],
        )
        .unwrap();
        assert!(latest_signature_impl(&conn, "a2").is_null());

        // 会话不存在 / 已软删 ⇒ 送签报错，不得静默留痕
        assert!(sign_session_impl(&conn, "ghost", None).is_err());
        conn.execute(
            "UPDATE sessions SET deleted_at=datetime('now') WHERE alignment_id='a2'",
            [],
        )
        .unwrap();
        assert!(
            sign_session_impl(&conn, "a2", None).is_err(),
            "软删除会话不得送签"
        );
    }

    /// 桌面规范（HIG：破坏性操作必须可撤销）：删除会话 = 打标 `deleted_at`，撤销 = 清标记。
    /// 钉住三件事：① 已删会话对详情 / 统计不可见（口径统一，不留只改一半的读取路径）；
    /// ② 子表原地保留（否则撤销回不来）；③ 撤销对「不存在」报错、对「未删除」是空操作。
    #[test]
    fn soft_delete_and_restore_roundtrip() {
        let conn = setup();
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, review_status)
             VALUES ('a1','s1','c1','i1','pending')",
            [],
        )
        .unwrap();
        assert_eq!(data_health_impl(&conn).unwrap().pending_reviews, 1);
        assert_eq!(data_health_impl(&conn).unwrap().reports_aligned, 1);

        delete_session_impl(&conn, "a1").unwrap();
        assert!(
            get_session_full_impl(&conn, "a1").unwrap().is_none(),
            "软删除会话不应仍可读取（详情 / 流水线输入都走本函数）"
        );
        assert_eq!(data_health_impl(&conn).unwrap().reports_aligned, 0);
        assert_eq!(
            data_health_impl(&conn).unwrap().pending_reviews,
            0,
            "已删会话的 pending mappings 不应计入待复核"
        );
        let mappings: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mappings, 1, "软删除不得连带清理子表 —— 撤销要能原样恢复");

        restore_session_impl(&conn, "a1").unwrap();
        assert!(get_session_full_impl(&conn, "a1").unwrap().is_some());
        assert_eq!(data_health_impl(&conn).unwrap().pending_reviews, 1);

        // 对未处于删除状态的会话撤销 = 幂等空操作，且不写审计（否则留下 actor 为 NULL 的伪事件）
        let audit_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))
            .unwrap();
        restore_session_impl(&conn, "a1").unwrap();
        let audit_after: i64 = conn
            .query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            audit_before, audit_after,
            "空操作不应写 session_restore 审计"
        );

        // 行已不存在（如其后删报告被硬级联删除）→ 报错，前端据此提示而不是静默假成功
        conn.execute("DELETE FROM sessions WHERE alignment_id='a1'", [])
            .unwrap();
        assert!(restore_session_impl(&conn, "a1").is_err());
    }

    /// 软删除必须有回收路径（否则库只增不减）：超过保留期的打标行连同检查点一并物理清理，
    /// 期内的原样留着 —— 撤销窗口再晚也还能恢复。清理本身进审计链（`session_purge`）。
    #[test]
    fn purge_removes_only_expired_soft_deleted_sessions() {
        let conn = setup();
        delete_session_impl(&conn, "a1").unwrap(); // 刚删 —— 在保留期内
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, deleted_at)
             VALUES ('a2','r1', datetime('now','-40 days'))",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO checkpoints (thread_id, checkpoint_id, \"values\") VALUES ('a2','cp1','{}')",
            [],
        )
        .unwrap();

        assert_eq!(purge_deleted_sessions_impl(&conn, 30).unwrap(), 1);
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            count("SELECT COUNT(*) FROM sessions WHERE alignment_id='a2'"),
            0,
            "超过保留期的软删会话应被物理清理"
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM checkpoints WHERE thread_id='a2'"),
            0,
            "已清理会话的检查点必须一并清掉（否则残留可续跑对象）"
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM sessions WHERE alignment_id='a1'"),
            1,
            "保留期内的软删会话不得被清理"
        );
        let still_marked: bool = conn
            .query_row(
                "SELECT deleted_at FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap()
            .is_some();
        assert!(still_marked);
        assert_eq!(
            count("SELECT COUNT(*) FROM audit_log WHERE action='session_purge'"),
            1,
            "物理清理要留审计（谁在什么时候彻底丢了这条结论）"
        );
        // 幂等：再跑一次无事可做
        assert_eq!(purge_deleted_sessions_impl(&conn, 30).unwrap(), 0);
    }

    /// WP-05：落库时必须记下产出这条结论的 LLM 归因（模型 / 判定温度 / seed / 模板版本 / 端点类别）。
    /// 温度记的是**判定链路实际用的 0**，不是用户设置里的 0.7 —— 复现结论要靠前者。
    #[test]
    fn attribution_snapshot_records_model_temp_seed_prompt_and_endpoint() {
        let conn = setup();
        set_llm_settings(&conn, "https://api.example.com/v1", "qwen3.5:9b");
        record_llm_attribution(&conn, "a1").unwrap();
        let got: Snapshot = conn
            .query_row(
                "SELECT llm_model, llm_temperature, llm_seed, prompt_version, llm_endpoint_class
                 FROM sessions WHERE alignment_id='a1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(got.0.as_deref(), Some("qwen3.5:9b"));
        assert_eq!(got.1, Some(crate::import::llm::JUDGMENT_TEMPERATURE));
        assert_eq!(got.2, Some(crate::import::llm::JUDGMENT_SEED));
        assert_eq!(got.3.as_deref(), Some(crate::prompt_guard::PROMPT_VERSION));
        assert_eq!(got.4.as_deref(), Some("remote:api.example.com"));
    }

    /// 本机端点记为 local：一条「本地产出」的记录不需要出境解释
    #[test]
    fn attribution_snapshot_marks_loopback_as_local() {
        let conn = setup();
        set_llm_settings(&conn, "http://127.0.0.1:11434/v1", "qwen3.5:9b");
        record_llm_attribution(&conn, "a1").unwrap();
        let cls: Option<String> = conn
            .query_row(
                "SELECT llm_endpoint_class FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cls.as_deref(), Some("local"));
    }

    /// WP-05 关键约束：**只补空不覆盖**。归因来自产出结论的那一次运行；之后的重新保存 /
    /// 审批 / 状态更新若改写归因，就是拿今天的配置冒充昨天的结论（红线 R-I8）。
    #[test]
    fn attribution_snapshot_never_overwrites_an_earlier_run() {
        let conn = setup();
        set_llm_settings(&conn, "http://127.0.0.1:11434/v1", "model-A");
        record_llm_attribution(&conn, "a1").unwrap();
        set_llm_settings(&conn, "https://api.example.com/v1", "model-B");
        record_llm_attribution(&conn, "a1").unwrap();
        let got: (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT llm_model, llm_endpoint_class FROM sessions WHERE alignment_id='a1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            got.0.as_deref(),
            Some("model-A"),
            "归因必须是首次产出的那次运行"
        );
        assert_eq!(got.1.as_deref(), Some("local"));
    }

    /// sessions 归因五列的一行读数
    type Snapshot = (
        Option<String>,
        Option<f64>,
        Option<i64>,
        Option<String>,
        Option<String>,
    );

    /// 写 LLM 设置行（与前端 set_setting 同一路径：SQLite settings 表，key 固定）
    fn set_llm_settings(conn: &rusqlite::Connection, base_url: &str, model: &str) {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('tracelink.llm.settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [json!({ "baseURL": base_url, "model": model, "temperature": 0.7 }).to_string()],
        )
        .unwrap();
    }

    /// save_unmatched + get_session_full：unmatched（含 chapter_gates）与 evidence_chains 往返不丢失
    #[test]
    fn test_session_full_unmatched_and_chains_roundtrip() {
        let conn = setup();
        save_unmatched_impl(
            &conn,
            "a1",
            serde_json::json!({
                "standard_clauses_without_match": [
                    {"clause_id": "4.1", "standard_id": "s1", "reason": "必检项缺失：报告未检出"}
                ],
                "report_items_without_match": [
                    {"item_id": "i9", "reason": "未匹配到标准条款"}
                ],
                "chapter_gates": [
                    {"chapter_id": "7", "standard_id": "s1", "reason": "章节范围不适用(declared)：设备不匹配"}
                ]
            }),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO evidence_chains (alignment_id, ev_id, clause, report_item, finding, standard_location, report_location) VALUES ('a1','e1','4.1','i1','绝缘电阻偏低','第4.1条','P.12')",
            [],
        )
        .unwrap();

        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        // unmatched 三分
        assert_eq!(
            full["unmatched"]["standard_clauses_without_match"][0]["clause_id"],
            "4.1"
        );
        assert_eq!(
            full["unmatched"]["standard_clauses_without_match"][0]["standard_id"],
            "s1"
        );
        assert_eq!(
            full["unmatched"]["report_items_without_match"][0]["item_id"],
            "i9"
        );
        assert_eq!(full["unmatched"]["chapter_gates"][0]["chapter_id"], "7");
        assert_eq!(full["unmatched"]["chapter_gates"][0]["standard_id"], "s1");
        // evidence_chains
        assert_eq!(full["evidence_chains"][0]["ev_id"], "e1");
        assert_eq!(full["evidence_chains"][0]["finding"], "绝缘电阻偏低");
    }

    /// get_session_full：无 unmatched / 证据链时返回空数组（前端不崩溃）
    #[test]
    fn test_session_full_empty_unmatched() {
        let conn = setup();
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        assert!(full["unmatched"]["standard_clauses_without_match"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(full["unmatched"]["report_items_without_match"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(full["unmatched"]["chapter_gates"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(full["evidence_chains"].as_array().unwrap().is_empty());
    }

    /// 人工复核闭环（A2）：update_mapping_review 更新状态/复核人/备注，get_session_full 回读一致；
    /// 不存在的映射返回 0 行（前端据此提示）。
    #[test]
    fn test_update_mapping_review_roundtrip() {
        let conn = setup();
        // 插入一条待复核映射（review_status 默认 pending）
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, match_type, review_status)
             VALUES ('a1','s1','4.1','i1','semantic','pending')",
            [],
        )
        .unwrap();

        // 确认：status=confirmed, reviewer=张三, note=确认
        let rows = update_mapping_review_impl(
            &conn,
            "a1",
            "s1",
            "4.1",
            "i1",
            "confirmed",
            Some("张三"),
            Some("确认无误"),
        )
        .unwrap();
        assert_eq!(rows, 1, "应更新 1 行");

        // 回读：review 字段一致
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        let m = &full["mappings"][0];
        assert_eq!(m["review"]["status"], "confirmed");
        assert_eq!(m["review"]["reviewer"], "张三");
        assert_eq!(m["review"]["note"], "确认无误");
        assert!(
            m["review"]["reviewed_at"]
                .as_str()
                .map(|s| !s.is_empty())
                .unwrap_or(false),
            "reviewed_at 应被写入"
        );

        // 驳回：status=rejected, note=条款不适用
        let rows = update_mapping_review_impl(
            &conn,
            "a1",
            "s1",
            "4.1",
            "i1",
            "rejected",
            Some("李四"),
            Some("该条款不适用本设备"),
        )
        .unwrap();
        assert_eq!(rows, 1);
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        assert_eq!(full["mappings"][0]["review"]["status"], "rejected");
        assert_eq!(full["mappings"][0]["review"]["note"], "该条款不适用本设备");

        // 不存在的映射：返回 0 行
        let rows =
            update_mapping_review_impl(&conn, "a1", "s1", "9.9", "iX", "confirmed", None, None)
                .unwrap();
        assert_eq!(rows, 0, "不存在的映射应返回 0 行");
    }

    // ---- WP-09d：复核矩阵改由 Rust 重算（前端不再本地克隆 buildMatrix）----

    /// 复核用最小场景：条款 4.1（必检，已映射）、条款 4.2（必检，未匹配）、报告项 i1
    fn seed_review_scene(conn: &rusqlite::Connection) {
        conn.execute(
            "INSERT INTO clauses (standard_id, clause_id, title, requirement_type, test_requirement)
             VALUES ('s1','4.1','绝缘电阻','mandatory','{\"item_name\":\"绝缘电阻测量\"}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses (standard_id, clause_id, title, requirement_type)
             VALUES ('s1','4.2','绕组变形','mandatory')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (report_id, item_id, name) VALUES ('r1','i1','绝缘电阻测量')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, match_type, review_status)
             VALUES ('a1','s1','4.1','i1','semantic','pending')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO unmatched (alignment_id, side, ref_id, standard_id, reason)
             VALUES ('a1','standard','4.2','s1','必检项缺失：报告未检出')",
            [],
        )
        .unwrap();
    }

    /// 校验结果一行（pass 判定 = 合规）
    fn seed_pass_check(conn: &rusqlite::Connection) {
        conn.execute(
            "INSERT INTO check_results (alignment_id, mapping_key, check_type, result, borderline, numeric_warning)
             VALUES ('a1','s1#4.1','限值比对','pass',0,0)",
            [],
        )
        .unwrap();
    }

    fn matrix_from_db(conn: &rusqlite::Connection) -> serde_json::Value {
        get_session_full_impl(conn, "a1").unwrap().unwrap()["matrix"].clone()
    }

    fn audit_actions(conn: &rusqlite::Connection) -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT action FROM audit_log WHERE entity_id = 'a1' ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    /// 复核一次动作 ⇒ 同一事务里重算并改写 matrix_rows，且把重算结果回传给前端。
    /// 这是 WP-09d 的核心：结论（红绿灯）只能由 Rust 一处产出，前端不再自己算一遍。
    #[test]
    fn review_recomputes_matrix_rows_and_returns_them() {
        let conn = setup();
        seed_review_scene(&conn);
        seed_pass_check(&conn);

        let res = update_mapping_review_with_matrix_impl(
            &conn,
            "a1",
            "s1",
            "4.1",
            "i1",
            "confirmed",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(res["updated"], 1);
        // 回传的矩阵 == 库里落下的矩阵（前端渲染的就是持久化后的结论，不是另一份计算）
        assert_eq!(res["matrix"], matrix_from_db(&conn));
        let m = &res["matrix"];
        assert_eq!(m.as_array().unwrap().len(), 2, "4.1 映射行 + 4.2 未匹配行");
        assert_eq!(m[0]["item"], "绝缘电阻测量 (4.1)");
        assert_eq!(m[0]["status"], "green");
        assert_eq!(m[0]["reason"], "已检且合规");
        assert_eq!(m[1]["item"], "绕组变形 (4.2)");
        assert_eq!(m[1]["status"], "red", "必检项未匹配");
    }

    /// 驳回 ⇒ 条款回到未匹配（必检红灯），理由带「人工驳回：备注」，由 Rust 算出并落库
    #[test]
    fn review_reject_recomputes_matrix_as_unmatched() {
        let conn = setup();
        seed_review_scene(&conn);
        seed_pass_check(&conn);
        let res = update_mapping_review_with_matrix_impl(
            &conn,
            "a1",
            "s1",
            "4.1",
            "i1",
            "rejected",
            Some("李四"),
            Some("该条款不适用本设备"),
        )
        .unwrap();
        assert_eq!(res["matrix"][0]["status"], "red");
        assert_eq!(
            res["matrix"][0]["reason"], "人工驳回：该条款不适用本设备",
            "驳回原因必须进矩阵行（它是最终结论的一部分）"
        );
        assert_eq!(res["matrix"], matrix_from_db(&conn));
    }

    /// 映射不存在（updated=0）⇒ 什么都没改，矩阵也不许被重写
    #[test]
    fn review_of_missing_mapping_leaves_matrix_untouched() {
        let conn = setup();
        seed_review_scene(&conn);
        seed_pass_check(&conn);
        conn.execute(
            "INSERT INTO matrix_rows (alignment_id, row_index, standard, item, requirement_type, status, reason)
             VALUES ('a1',0,'GB/T 1','绝缘电阻测量 (4.1)','mandatory','green','已检且合规')",
            [],
        )
        .unwrap();
        let res = update_mapping_review_with_matrix_impl(
            &conn,
            "a1",
            "s1",
            "9.9",
            "iX",
            "confirmed",
            None,
            None,
        )
        .unwrap();
        assert_eq!(res["updated"], 0);
        assert!(
            res["matrix"].as_array().unwrap().is_empty(),
            "未更新就不该回传新矩阵"
        );
        let m = matrix_from_db(&conn);
        assert_eq!(m.as_array().unwrap().len(), 1, "库里矩阵保持原样");
        assert_eq!(m[0]["item"], "绝缘电阻测量 (4.1)");
    }

    /// 验证阶段之前复核（无任何 check_results）⇒ 只能是灰色「已匹配，待限值比对」，
    /// 不许凭空变绿：没有校验结果的绿灯是假结论（build_matrix 与 build_partial_matrix 的分工）
    #[test]
    fn review_before_checks_yields_gray_not_green() {
        let conn = setup();
        seed_review_scene(&conn);
        let res = update_mapping_review_with_matrix_impl(
            &conn,
            "a1",
            "s1",
            "4.1",
            "i1",
            "confirmed",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(res["matrix"][0]["status"], "gray");
        assert_eq!(res["matrix"][0]["reason"], "已匹配，待限值比对");
    }

    /// 复核改结论必须留痕：mapping_review 与 matrix_save 两条审计在同一事务里
    #[test]
    fn review_records_audit_for_both_the_mapping_and_the_matrix() {
        let conn = setup();
        seed_review_scene(&conn);
        seed_pass_check(&conn);
        update_mapping_review_with_matrix_impl(
            &conn,
            "a1",
            "s1",
            "4.1",
            "i1",
            "confirmed",
            Some("张三"),
            None,
        )
        .unwrap();
        let actions = audit_actions(&conn);
        assert!(
            actions.contains(&"mapping_review".to_string()),
            "{actions:?}"
        );
        assert!(actions.contains(&"matrix_save".to_string()), "{actions:?}");
    }

    // ---- 人工补充映射（§5.3 阶段 D「➕ 补充映射」）----

    /// 补充映射：插入映射 + 从未匹配移除该条款 + 重算矩阵（该条款由红「必检项缺失」变灰「已匹配，待限值比对」）。
    /// 关键：不删未匹配行则矩阵去重保留最严重状态，补的映射会被红行盖住。
    #[test]
    fn add_mapping_inserts_removes_unmatched_and_recomputes_matrix() {
        let conn = setup();
        seed_review_scene(&conn); // 4.1 已映射(pending)、4.2 未匹配(mandatory)
                                  // 前置：4.2 在未匹配清单里（必检 → 红）
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        assert_eq!(
            full["unmatched"]["standard_clauses_without_match"][0]["clause_id"],
            "4.2"
        );

        let res = add_mapping_impl(&conn, "a1", "s1", "4.2", "i1", Some("人工"), None).unwrap();
        assert_eq!(res["added"], 1);
        // 回传矩阵 == 库里矩阵（结论只有一个产出口）
        assert_eq!(res["matrix"], matrix_from_db(&conn));
        // 4.2 从未匹配清单移除
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        assert!(
            full["unmatched"]["standard_clauses_without_match"]
                .as_array()
                .unwrap()
                .is_empty(),
            "补了映射的条款必须从未匹配清单移除"
        );
        // 矩阵：4.1 + 4.2 两行，均为灰「已匹配，待限值比对」（无 check_results）
        let m = &res["matrix"];
        assert_eq!(m.as_array().unwrap().len(), 2, "4.1 映射行 + 4.2 新映射行");
        let row_42 = m
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["item"].as_str() == Some("绕组变形 (4.2)"))
            .unwrap();
        assert_eq!(row_42["status"], "gray", "补的映射在无校验时是灰灯，不是红");
        assert_eq!(row_42["reason"], "已匹配，待限值比对");
    }

    /// 补充映射去重：同一 (standard, clause, item) 已存在 ⇒ added=0，不重复建、不动矩阵。
    #[test]
    fn add_mapping_dedup_returns_zero() {
        let conn = setup();
        seed_review_scene(&conn);
        let first = add_mapping_impl(&conn, "a1", "s1", "4.2", "i1", Some("人工"), None).unwrap();
        assert_eq!(first["added"], 1);
        let second = add_mapping_impl(&conn, "a1", "s1", "4.2", "i1", Some("人工"), None).unwrap();
        assert_eq!(second["added"], 0, "重复补充应返回 0");
        assert!(
            second["matrix"].as_array().unwrap().is_empty(),
            "未新增就不回传新矩阵"
        );
        // mappings 表里该 (s1,4.2,i1) 只有一行
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1' AND standard_id='s1' AND clause_id='4.2' AND item_id='i1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    /// 补充映射同步 checkpoint：检验读的是 checkpoint 的 state.mappings（非 DB 表），
    /// 不同步则「确认匹配，开始检验」续跑时新映射不被检验。
    #[test]
    fn add_mapping_syncs_checkpoint_mappings_and_unmatched() {
        let conn = setup();
        seed_review_scene(&conn);
        // 造一个 match_confirmed 检查点（含 4.1 映射 + 4.2 未匹配）
        let mut st = crate::alignment::state::PipelineState::new_alignment(json!([]), json!({}));
        st.mappings = Some(json!([{
            "standard_ref": {"standard_id": "s1", "clause_id": "4.1"},
            "report_ref": {"item_id": "i1"}
        }]));
        st.unmatched = Some(json!({
            "standard_clauses_without_match": [{"standard_id": "s1", "clause_id": "4.2", "reason": "必检项缺失"}],
            "report_items_without_match": [],
            "chapter_gates": []
        }));
        st.phase = Some(crate::alignment::state::PHASE_MATCH_CONFIRMED.to_string());
        crate::alignment::checkpoint::save_pipeline_state(&conn, "a1", &st).unwrap();

        add_mapping_impl(&conn, "a1", "s1", "4.2", "i1", Some("人工"), None).unwrap();

        // 回读 checkpoint：state.mappings 含新映射，state.unmatched 不再含 4.2
        let cp = crate::alignment::checkpoint::load_pipeline_state(&conn, "a1").unwrap();
        let m_arr = cp.mappings.as_ref().unwrap().as_array().unwrap();
        assert_eq!(m_arr.len(), 2, "checkpoint 应含 4.1 + 4.2 两条映射");
        assert!(
            m_arr.iter().any(|m| {
                m["standard_ref"]["clause_id"] == "4.2" && m["report_ref"]["item_id"] == "i1"
            }),
            "checkpoint 的 state.mappings 必须含新补的映射（否则续跑检验漏掉它）"
        );
        let u_arr = cp
            .unmatched
            .as_ref()
            .unwrap()
            .get("standard_clauses_without_match")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(
            u_arr.iter().all(|u| u["clause_id"] != "4.2"),
            "checkpoint 的 state.unmatched 必须移除已补映射的条款"
        );
    }

    /// 补充映射留痕：mapping_add 审计（谁 / 补了哪条）。
    #[test]
    fn add_mapping_records_audit() {
        let conn = setup();
        seed_review_scene(&conn);
        add_mapping_impl(
            &conn,
            "a1",
            "s1",
            "4.2",
            "i1",
            Some("张三"),
            Some("人工补配"),
        )
        .unwrap();
        let actions = audit_actions(&conn);
        assert!(actions.contains(&"mapping_add".to_string()), "{actions:?}");
    }

    /// 引用覆盖（N4）的必检条款：重算后端到端仍须是灰灯。
    /// 「不适用 / 引用覆盖不算缺失」这条判据读的是 `covered_by_reference` 字段，而它过去只活在
    /// 流水线内存里 —— 重算改成从库里重建，字段不落库就会在每次复核时把这些条款误报成红灯。
    #[test]
    fn review_keeps_reference_covered_clause_gray() {
        let conn = setup();
        seed_review_scene(&conn);
        seed_pass_check(&conn);
        save_unmatched_impl(
            &conn,
            "a1",
            json!({
                "standard_clauses_without_match": [{
                    "clause_id": "4.2", "standard_id": "s1",
                    "reason": "引用覆盖：由第4.1条的检测项覆盖（引用链 GB/T 1 → GB 50150）",
                    "covered_by_reference": "4.1"
                }],
                "report_items_without_match": [], "chapter_gates": []
            }),
        )
        .unwrap();
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        assert_eq!(
            full["unmatched"]["standard_clauses_without_match"][0]["covered_by_reference"], "4.1",
            "引用覆盖字段必须落库并回读"
        );
        let res = update_mapping_review_with_matrix_impl(
            &conn,
            "a1",
            "s1",
            "4.1",
            "i1",
            "confirmed",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(
            res["matrix"][1]["status"], "gray",
            "引用覆盖的必检条款不得被重算成红灯（误报会让人学会忽略红灯）"
        );
    }
    /// persist_pipeline_result_impl：会话 + 映射 + 矩阵 + 证据链 + 检验方案 全部落库
    #[test]
    fn test_persist_pipeline_result_impl() {
        let conn = setup();
        let result = json!({
            "standards": [{"standard_id": "s1", "standard_no": "GB/T 1"}],
            "report": {"report_id": "r1", "report_no": "R1"},
            "session": {
                "alignment_session": {
                    "alignment_id": "a1", "engine_version": "langgraph-v0.1",
                    "status": "completed", "operator": "TraceLink LLM 流水线"
                },
                "mapping_layer": {
                    "mappings": [{"standard_ref": {"standard_id": "s1", "clause_id": "4.1"}, "report_ref": {"item_id": "i1"}, "match_type": "semantic", "confidence": "high"}],
                    "unmatched": {"standard_clauses_without_match": [{"standard_id": "s1", "clause_id": "4.2", "reason": "x"}], "report_items_without_match": [], "chapter_gates": []}
                },
                "verification": {"report_to_standard": {"checks": [{"mapping_key": "s1#4.1", "check_type": "limit", "result": "pass"}]}},
                "check_plans": [{"plan_id": "p1"}],
                "output": {
                    "traffic_light_matrix": [{"standard": "GB/T 1", "item": "4.1", "requirement_type": "mandatory", "status": "green", "reason": "ok"}],
                    "evidence_chains": [{"id": "EV-001", "clause": "4.1", "report_item": "i1", "finding": "ok"}],
                    "summary": {"overall_conclusion": "pass"}
                }
            }
        });
        persist_pipeline_result_impl(&conn, "a1", &result).unwrap();

        // 会话
        let status: String = conn
            .query_row(
                "SELECT status FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "completed");
        // 映射
        let n_map: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_map, 1);
        // 未匹配
        let n_um: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM unmatched WHERE alignment_id='a1' AND side='standard'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_um, 1);
        // 检查结果
        let n_chk: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM check_results WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_chk, 1);
        // 矩阵
        let n_mat: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM matrix_rows WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_mat, 1);
        // 证据链
        let n_ev: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM evidence_chains WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_ev, 1);
        // 检验方案（checkpoints 表，ns=check_plans）
        let n_cp: i64 = conn.query_row("SELECT COUNT(*) FROM checkpoints WHERE thread_id='a1' AND checkpoint_ns='check_plans'", [], |r| r.get(0)).unwrap();
        assert_eq!(n_cp, 1);
    }

    /// persist_pipeline_result：重持久化已存在会话（mappings 为空）不得级联删除其已有映射
    /// （旧 INSERT OR REPLACE 会先删会话行级联清空子表，且空 mappings 不重写 → 数据丢失）
    #[test]
    fn test_persist_pipeline_result_upsert_keeps_mappings() {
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

        // 以空 mappings 重持久化（模拟降级/部分结果）
        let result = json!({
            "session": {
                "alignment_session": { "engine_version": "1.0", "status": "completed", "operator": "op" },
                "mapping_layer": { "mappings": [], "unmatched": null },
                "verification": { "report_to_standard": { "checks": [] } },
                "output": { "traffic_light_matrix": [], "evidence_chains": [] }
            },
            "report": { "report_id": "r1" },
            "standards": []
        });
        persist_pipeline_result_impl(&conn, "s1", &result).unwrap();

        // 会话保留、字段已更新
        let s: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE alignment_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(s, 1, "session 不得被删除");
        let op: String = conn
            .query_row(
                "SELECT operator FROM sessions WHERE alignment_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(op, "op");
        // 已有映射保留（旧逻辑会级联删除且不恢复）
        let m: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(m, 1, "已有 mappings 不得被级联删除");
    }

    /// WP-01（C1）：persist_pipeline_result 中途失败时必须整体回滚 ——
    /// 会话行不得停留在"已改成 completed、标准关联没换过来"的半套状态。
    #[test]
    fn test_persist_pipeline_result_rolls_back_on_failure() {
        let conn = setup();
        let before: String = conn
            .query_row(
                "SELECT status FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();

        let result = json!({
            "standards": [{"standard_id": "ghost-standard-not-in-db"}],
            "report": {"report_id": "r1"},
            "session": {
                "alignment_session": { "engine_version": "1.0", "status": "completed", "operator": "op" },
                "mapping_layer": { "mappings": [], "unmatched": null },
                "verification": { "report_to_standard": { "checks": [] } },
                "output": { "traffic_light_matrix": [], "evidence_chains": [] }
            }
        });
        let err = persist_pipeline_result(&conn, "a1", &result).expect_err("FK 违反应导致整体失败");
        assert!(
            err.to_lowercase().contains("constraint") || err.contains("FOREIGN KEY"),
            "应报告失败原因，实际：{err}"
        );

        let after: String = conn
            .query_row(
                "SELECT status FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(after, before, "失败后会话行必须回滚到原状态");
        let n_ss: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM session_standards WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_ss, 1, "失败后原有标准关联不得被删掉");
    }

    // ---- 数据健康总览（§6.3）----

    /// 基础计数：setup 建了 1 标准 / 1 报告 / 1 会话，无本体 / 无待复核 / 无导入任务
    #[test]
    fn data_health_base_counts() {
        let conn = setup();
        let h = data_health_impl(&conn).unwrap();
        assert_eq!(h.standards, 1);
        assert_eq!(h.standards_ontology_done, 0, "未标引本体时不算完整");
        assert_eq!(h.reports, 1);
        assert_eq!(h.reports_aligned, 1, "有会话即已对齐");
        assert_eq!(h.pending_reviews, 0);
        assert_eq!(h.import_failed, 0);
    }

    /// 本体完整：只有 clause_onto_status='done' 计入 M（failed/empty 不计）
    #[test]
    fn data_health_counts_ontology_done_only() {
        let conn = setup();
        conn.execute(
            "UPDATE standards SET clause_onto_status='done' WHERE standard_id='s1'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name, clause_onto_status) VALUES ('s2','GB/T 2','标准2','failed')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name, clause_onto_status) VALUES ('s3','GB/T 3','标准3','empty')",
            [],
        )
        .unwrap();
        let h = data_health_impl(&conn).unwrap();
        assert_eq!(h.standards, 3);
        assert_eq!(h.standards_ontology_done, 1, "只有 done 计入本体完整");
    }

    /// 已对齐按 DISTINCT report_id：同一报告多个会话只算 1 个已对齐
    #[test]
    fn data_health_aligned_is_distinct_report() {
        let conn = setup();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r2','R2')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id) VALUES ('a2','r1')",
            [],
        )
        .unwrap();
        let h = data_health_impl(&conn).unwrap();
        assert_eq!(h.reports, 2);
        assert_eq!(
            h.reports_aligned, 1,
            "r1 两个会话仍只算 1 个已对齐；r2 无会话不算"
        );
    }

    /// 待复核：只计 mappings.review_status='pending'（confirmed 不计）
    #[test]
    fn data_health_counts_pending_reviews() {
        let conn = setup();
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, review_status) VALUES ('a1','s1','c1','i1','pending')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO mappings (alignment_id, standard_id, clause_id, item_id, review_status) VALUES ('a1','s1','c2','i2','confirmed')",
            [],
        )
        .unwrap();
        let h = data_health_impl(&conn).unwrap();
        assert_eq!(h.pending_reviews, 1, "只计 pending，confirmed 不计");
    }

    /// 导入失败：只计 import_jobs.status='failed'（running/done 不计）
    #[test]
    fn data_health_counts_import_failed() {
        let conn = setup();
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, status) VALUES ('j1','standard','/a.pdf','failed')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, status) VALUES ('j2','report','/b.pdf','running')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO import_jobs (job_id, kind, source_path, status) VALUES ('j3','report','/c.pdf','done')",
            [],
        )
        .unwrap();
        let h = data_health_impl(&conn).unwrap();
        assert_eq!(h.import_failed, 1, "只计 failed");
    }

    // ---- 调整映射（§5.3 阶段 D「✏️ 调整映射」：改配对 / 拆 / 合）----

    /// 移除映射：删 (条款, 检测项) 对；条款若无其他映射则加回未匹配（必检 → 红），矩阵重算。
    #[test]
    fn remove_mapping_removes_pair_and_readds_unmatched() {
        let conn = setup();
        seed_review_scene(&conn); // 4.1→i1 已映射、4.2 未匹配
                                  // 先给 4.2 补一条映射（4.2→i1），使其脱离未匹配
        add_mapping_impl(&conn, "a1", "s1", "4.2", "i1", Some("人工"), None).unwrap();
        // 再移除它 → 4.2 应回到未匹配
        let res = remove_mapping_impl(&conn, "a1", "s1", "4.2", "i1", Some("人工"), None).unwrap();
        assert_eq!(res["removed"], 1);
        assert_eq!(res["matrix"], matrix_from_db(&conn), "回传矩阵 == 库里矩阵");
        // mappings 表里 (s1,4.2,i1) 已删
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1' AND standard_id='s1' AND clause_id='4.2' AND item_id='i1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "映射对必须被删");
        // 4.2 回到未匹配清单（必检 → 红）
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        let u = full["unmatched"]["standard_clauses_without_match"]
            .as_array()
            .unwrap();
        assert!(
            u.iter().any(|x| x["clause_id"] == "4.2"),
            "条款无其他映射时必须加回未匹配"
        );
        // 矩阵：4.2 行变红「必检项缺失」
        let row_42 = res["matrix"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["item"].as_str() == Some("绕组变形 (4.2)"))
            .unwrap();
        assert_eq!(row_42["status"], "red", "移除后必检条款回到红灯");
    }

    /// 移除映射：条款还有其他映射时，不得加回未匹配（仍算已匹配）。
    #[test]
    fn remove_mapping_keeps_matched_when_clause_still_mapped() {
        let conn = setup();
        seed_review_scene(&conn); // 4.1→i1
        conn.execute(
            "INSERT INTO report_items (report_id, item_id, name) VALUES ('r1','i2','绕组变形')",
            [],
        )
        .unwrap();
        // 4.1 拆成两个映射：i1 + i2
        add_mapping_impl(&conn, "a1", "s1", "4.1", "i2", Some("人工"), None).unwrap();
        // 移除其中一个（i1）→ 4.1 仍有 i2，不算未匹配
        let res = remove_mapping_impl(&conn, "a1", "s1", "4.1", "i1", Some("人工"), None).unwrap();
        assert_eq!(res["removed"], 1);
        let full = get_session_full_impl(&conn, "a1").unwrap().unwrap();
        let u = full["unmatched"]["standard_clauses_without_match"]
            .as_array()
            .unwrap();
        assert!(
            u.iter().all(|x| x["clause_id"] != "4.1"),
            "条款仍有其他映射时不得加回未匹配"
        );
        // 4.1→i2 仍在
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1' AND standard_id='s1' AND clause_id='4.1' AND item_id='i2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "未移除的映射对必须保留");
    }

    /// 移除映射同步 checkpoint：检验读 checkpoint 的 state.mappings（非 DB 表），
    /// 不同步则续跑检验仍会拿已移除的映射去比。
    #[test]
    fn remove_mapping_syncs_checkpoint() {
        let conn = setup();
        seed_review_scene(&conn);
        let mut st = crate::alignment::state::PipelineState::new_alignment(json!([]), json!({}));
        st.mappings = Some(json!([
            {"standard_ref": {"standard_id": "s1", "clause_id": "4.1"}, "report_ref": {"item_id": "i1"}}
        ]));
        st.unmatched = Some(json!({
            "standard_clauses_without_match": [],
            "report_items_without_match": [],
            "chapter_gates": []
        }));
        st.phase = Some(crate::alignment::state::PHASE_MATCH_CONFIRMED.to_string());
        crate::alignment::checkpoint::save_pipeline_state(&conn, "a1", &st).unwrap();

        remove_mapping_impl(&conn, "a1", "s1", "4.1", "i1", Some("人工"), None).unwrap();

        let cp = crate::alignment::checkpoint::load_pipeline_state(&conn, "a1").unwrap();
        let m_arr = cp.mappings.as_ref().unwrap().as_array().unwrap();
        assert!(
            m_arr.iter().all(|m| {
                !(m["standard_ref"]["clause_id"] == "4.1" && m["report_ref"]["item_id"] == "i1")
            }),
            "checkpoint 的 state.mappings 必须移除已删的映射"
        );
        let u_arr = cp
            .unmatched
            .as_ref()
            .unwrap()
            .get("standard_clauses_without_match")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(
            u_arr.iter().any(|u| u["clause_id"] == "4.1"),
            "条款无其他映射时 checkpoint 的 state.unmatched 必须加回该条款"
        );
    }

    /// 移除映射留痕：mapping_remove 审计。
    #[test]
    fn remove_mapping_records_audit() {
        let conn = setup();
        seed_review_scene(&conn);
        remove_mapping_impl(&conn, "a1", "s1", "4.1", "i1", Some("张三"), None).unwrap();
        let actions = audit_actions(&conn);
        assert!(
            actions.contains(&"mapping_remove".to_string()),
            "{actions:?}"
        );
    }

    /// 改配对：条款从 i1 改配到 i2（删旧对 + 加新对，原子）。
    #[test]
    fn change_mapping_remaps_item() {
        let conn = setup();
        seed_review_scene(&conn); // 4.1→i1
        conn.execute(
            "INSERT INTO report_items (report_id, item_id, name) VALUES ('r1','i2','绕组变形')",
            [],
        )
        .unwrap();
        let res =
            change_mapping_impl(&conn, "a1", "s1", "4.1", "i1", "i2", Some("人工"), None).unwrap();
        assert_eq!(res["changed"], 1);
        assert_eq!(res["matrix"], matrix_from_db(&conn));
        // 旧对 (4.1,i1) 删、新对 (4.1,i2) 建
        let c_old: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1' AND standard_id='s1' AND clause_id='4.1' AND item_id='i1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let c_new: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1' AND standard_id='s1' AND clause_id='4.1' AND item_id='i2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c_old, 0, "旧映射对必须删");
        assert_eq!(c_new, 1, "新映射对必须建");
    }

    /// 改配对 no-op：old==new 或旧映射不存在 ⇒ changed=0，不动矩阵。
    #[test]
    fn change_mapping_noop_when_same_or_missing() {
        let conn = setup();
        seed_review_scene(&conn);
        let same =
            change_mapping_impl(&conn, "a1", "s1", "4.1", "i1", "i1", Some("人工"), None).unwrap();
        assert_eq!(same["changed"], 0, "old==new 应 no-op");
        assert!(same["matrix"].as_array().unwrap().is_empty());
        let missing =
            change_mapping_impl(&conn, "a1", "s1", "9.9", "i1", "i2", Some("人工"), None).unwrap();
        assert_eq!(missing["changed"], 0, "旧映射不存在应 no-op");
    }

    /// 改配对去重：新对已存在 ⇒ 只删旧对，不重复建（4.1 最终只映射 i2）。
    #[test]
    fn change_mapping_dedup_when_new_exists() {
        let conn = setup();
        seed_review_scene(&conn); // 4.1→i1
        conn.execute(
            "INSERT INTO report_items (report_id, item_id, name) VALUES ('r1','i2','绕组变形')",
            [],
        )
        .unwrap();
        // 4.1 已同时映射 i1 和 i2
        add_mapping_impl(&conn, "a1", "s1", "4.1", "i2", Some("人工"), None).unwrap();
        // 改配对 i1→i2：i2 已存在，只删 i1
        let res =
            change_mapping_impl(&conn, "a1", "s1", "4.1", "i1", "i2", Some("人工"), None).unwrap();
        assert_eq!(res["changed"], 1);
        let c_i2: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mappings WHERE alignment_id='a1' AND standard_id='s1' AND clause_id='4.1' AND item_id='i2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c_i2, 1, "新对已存在时不得重复建");
    }

    /// 改配对同步 checkpoint + 留痕：state.mappings 换 item，审计 mapping_change（from/to）。
    #[test]
    fn change_mapping_syncs_checkpoint_and_audit() {
        let conn = setup();
        seed_review_scene(&conn);
        conn.execute(
            "INSERT INTO report_items (report_id, item_id, name) VALUES ('r1','i2','绕组变形')",
            [],
        )
        .unwrap();
        let mut st = crate::alignment::state::PipelineState::new_alignment(json!([]), json!({}));
        st.mappings = Some(json!([
            {"standard_ref": {"standard_id": "s1", "clause_id": "4.1"}, "report_ref": {"item_id": "i1"}}
        ]));
        st.unmatched = Some(json!({
            "standard_clauses_without_match": [],
            "report_items_without_match": [],
            "chapter_gates": []
        }));
        st.phase = Some(crate::alignment::state::PHASE_MATCH_CONFIRMED.to_string());
        crate::alignment::checkpoint::save_pipeline_state(&conn, "a1", &st).unwrap();

        change_mapping_impl(&conn, "a1", "s1", "4.1", "i1", "i2", Some("张三"), None).unwrap();

        let cp = crate::alignment::checkpoint::load_pipeline_state(&conn, "a1").unwrap();
        let m_arr = cp.mappings.as_ref().unwrap().as_array().unwrap();
        assert!(
            m_arr.iter().any(|m| {
                m["standard_ref"]["clause_id"] == "4.1" && m["report_ref"]["item_id"] == "i2"
            }),
            "checkpoint 的 state.mappings 必须换成新 item"
        );
        assert!(
            m_arr.iter().all(|m| {
                !(m["standard_ref"]["clause_id"] == "4.1" && m["report_ref"]["item_id"] == "i1")
            }),
            "checkpoint 的 state.mappings 必须移除旧 item"
        );
        let actions = audit_actions(&conn);
        assert!(
            actions.contains(&"mapping_change".to_string()),
            "{actions:?}"
        );
    }
}
