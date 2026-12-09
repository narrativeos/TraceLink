use super::*;
use serde::{Deserialize, Serialize};

/// 合并两个概念：把 source 的标引 + 子节点迁移到 target，删除 source。
/// 冲突处理：target 已有的 (standard_id/report_id, property_id) 标引保留 target，删除 source 的。
/// 返回迁移的标引行数。前端需先校验 source 不是 target 的后代（防环）。
pub fn merge_ontology_concepts_impl(
    conn: &mut rusqlite::Connection,
    source_id: &str,
    target_id: &str,
) -> Result<i64, String> {
    if source_id == target_id {
        return Err("源概念和目标概念不能相同".to_string());
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    // 1. 迁移标准标引（target 已有的 (standard_id, property_id) 保留 target，删除 source 的）
    tx.execute(
        "DELETE FROM standard_ontology WHERE concept_id = ?1 AND EXISTS (
            SELECT 1 FROM standard_ontology t WHERE t.concept_id = ?2
              AND t.standard_id = standard_ontology.standard_id AND t.property_id = standard_ontology.property_id
        )",
        rusqlite::params![source_id, target_id],
    )
    .map_err(|e| e.to_string())?;
    let std_migrated = tx
        .execute(
            "UPDATE standard_ontology SET concept_id = ?2 WHERE concept_id = ?1",
            rusqlite::params![source_id, target_id],
        )
        .map_err(|e| e.to_string())?;
    // 2. 迁移报告标引
    tx.execute(
        "DELETE FROM report_ontology WHERE concept_id = ?1 AND EXISTS (
            SELECT 1 FROM report_ontology t WHERE t.concept_id = ?2
              AND t.report_id = report_ontology.report_id AND t.property_id = report_ontology.property_id
        )",
        rusqlite::params![source_id, target_id],
    )
    .map_err(|e| e.to_string())?;
    let rep_migrated = tx
        .execute(
            "UPDATE report_ontology SET concept_id = ?2 WHERE concept_id = ?1",
            rusqlite::params![source_id, target_id],
        )
        .map_err(|e| e.to_string())?;
    // 3. 子节点重挂到 target
    tx.execute(
        "UPDATE ontology_concepts SET parent_id = ?2 WHERE parent_id = ?1",
        rusqlite::params![source_id, target_id],
    )
    .map_err(|e| e.to_string())?;
    // 4. 删除 source + 记溯源（M4 P1：source=delete "merged into X"，target=update "absorbed X"）
    let source_old = tx.query_row(
        "SELECT name, aliases, parent_id, kind, source, description FROM ontology_concepts WHERE id = ?1",
        rusqlite::params![source_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?)),
    );
    match source_old {
        Ok((oname, oaliases, oparent, okind, osource, odesc)) => {
            let snapshot = serde_json::to_string(&serde_json::json!({
                "name": oname, "aliases": oaliases, "parentId": oparent,
                "kind": okind, "source": osource, "description": odesc
            }))
            .ok();
            tx.execute(
                "DELETE FROM ontology_concepts WHERE id = ?1",
                rusqlite::params![source_id],
            )
            .map_err(|e| e.to_string())?;
            let note = format!("merged into {}", target_id);
            record_ontology_provenance(
                &tx,
                "concept",
                source_id,
                "delete",
                osource.as_deref(),
                Some(note.as_str()),
                snapshot.as_deref(),
            )?;
            let note2 = format!("absorbed {}", source_id);
            record_ontology_provenance(
                &tx,
                "concept",
                target_id,
                "update",
                None,
                Some(note2.as_str()),
                None,
            )?;
        }
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            // source 不存在（防御），仅尝试删除
            tx.execute(
                "DELETE FROM ontology_concepts WHERE id = ?1",
                rusqlite::params![source_id],
            )
            .map_err(|e| e.to_string())?;
        }
        Err(e) => return Err(e.to_string()),
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(std_migrated as i64 + rep_migrated as i64)
}

/// 被标引引用的概念 id 集合（P4 孤儿概念检测用）：
/// 聚合 5 张标引表（standard/report/chapter/clause/item）的 concept_id 并集。
/// 不在此集合中的概念即「孤儿概念」（本体中无任何标引引用，可清理）。
pub fn get_referenced_concept_ids_impl(conn: &rusqlite::Connection) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let tables = [
        "SELECT concept_id FROM standard_ontology",
        "SELECT concept_id FROM report_ontology",
        "SELECT concept_id FROM chapter_ontology",
        "SELECT concept_id FROM clause_ontology",
        "SELECT concept_id FROM item_ontology",
    ];
    for sql in tables {
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
    }
    // 去重
    out.sort();
    out.dedup();
    Ok(out)
}

// ---- 概念横向关系（v24）：part_of / measures / related_to ----

// 概念关系默认值（M4 P0 ②）：LLM 提取 confidence=0.7 / source=llm
// 旧前端调用（无 confidence/source 字段）经 serde default 自动补齐，向后兼容
fn default_relation_confidence() -> f64 {
    0.7
}
fn default_relation_source() -> String {
    "llm".to_string()
}
fn default_relation_side() -> String {
    "standard".to_string()
}

/// 概念横向关系边
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConceptRelation {
    pub from_concept_id: String,
    pub to_concept_id: String,
    /// part_of | measures | related_to
    pub relation: String,
    /// 置信度 0-1：LLM 提取=0.7 / 复核确认=0.9 / 手动=1.0
    #[serde(default = "default_relation_confidence")]
    pub confidence: f64,
    /// 来源：llm / manual / review
    #[serde(default = "default_relation_source")]
    pub source: String,
    /// 领域侧（M4 P1 对称性度量）：standard / report / manual——哪个领域侧贡献了这条关系
    #[serde(default = "default_relation_side")]
    pub source_side: String,
    /// 具体来源文档（standard_id / report_id），用于多源佐证去重（WP-2）；空串=无具体文档
    #[serde(default)]
    pub source_ref: String,
    /// 状态：active / pending / pruned（WP-2 置信度治理；pending=单源 mined 待人工复核、pruned=衰减剪枝，二者召回时均排除）
    #[serde(default = "default_relation_status")]
    pub status: String,
    /// 独立来源佐证数（WP-2 多源佐证）：多少不同 (source_side, source_ref) 佐证了这条边
    #[serde(default = "default_corroborations")]
    pub corroborations: i64,
    /// 最后再确认时间（WP-2 时间衰减依据）
    #[serde(default)]
    pub last_confirmed_at: Option<String>,
    /// 版本（M4 P1）：每次实质变更 +1（新建=1）
    #[serde(default = "default_version")]
    pub version: i64,
    /// 最后修改时间（M4 P1）
    #[serde(default)]
    pub updated_at: Option<String>,
}

fn default_relation_status() -> String {
    "active".to_string()
}

fn default_corroborations() -> i64 {
    1
}

impl Default for ConceptRelation {
    fn default() -> Self {
        ConceptRelation {
            from_concept_id: String::new(),
            to_concept_id: String::new(),
            relation: String::new(),
            confidence: 0.7,
            source: "llm".to_string(),
            source_side: "standard".to_string(),
            source_ref: String::new(),
            status: "active".to_string(),
            corroborations: 1,
            last_confirmed_at: None,
            version: 1,
            updated_at: None,
        }
    }
}

/// 列出全部概念横向关系
pub fn list_concept_relations_impl(
    conn: &rusqlite::Connection,
) -> Result<Vec<ConceptRelation>, String> {
    let mut stmt = conn
        .prepare("SELECT from_concept_id, to_concept_id, relation, COALESCE(confidence, 0.7), COALESCE(source, 'llm'), COALESCE(source_side, 'standard'), COALESCE(source_ref, ''), COALESCE(status, 'active'), COALESCE(corroborations, 1), last_confirmed_at, version, updated_at FROM concept_relations ORDER BY from_concept_id, to_concept_id, relation")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(ConceptRelation {
                from_concept_id: r.get(0)?,
                to_concept_id: r.get(1)?,
                relation: r.get(2)?,
                confidence: r.get(3)?,
                source: r.get(4)?,
                source_side: r.get(5)?,
                source_ref: r.get(6)?,
                status: r.get(7)?,
                corroborations: r.get(8)?,
                last_confirmed_at: r.get(9)?,
                version: r.get(10)?,
                updated_at: Some(r.get(11)?),
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// 批量 upsert 概念横向关系（抽取/手动维护通用）；返回写入条数。
/// WP-2：置信度由模型（来源分级 + 多源佐证）权威计算，覆盖调用方传入的 confidence；
/// 每条边登记来源佐证（concept_relation_sources 去重），重算 status（剪枝判定）。
pub fn save_concept_relations_impl(
    conn: &mut rusqlite::Connection,
    relations: Vec<ConceptRelation>,
) -> Result<usize, String> {
    use crate::db::ontology::confidence;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for r in &relations {
        if r.from_concept_id.is_empty()
            || r.to_concept_id.is_empty()
            || r.from_concept_id == r.to_concept_id
        {
            continue;
        }
        let target_ref = format!("{}|{}|{}", r.from_concept_id, r.to_concept_id, r.relation);

        // 1. 登记来源佐证（去重：同一 (source_side, source_ref) 只算一次），返回独立来源数
        let corroborations = register_relation_source(
            &tx,
            &r.from_concept_id,
            &r.to_concept_id,
            &r.relation,
            &r.source,
            &r.source_side,
            &r.source_ref,
        )?;

        // 2. 取该边所有来源中的最高优先级来源作为边的 source（manual > review > llm > mined）
        let edge_source =
            best_relation_source(&tx, &r.from_concept_id, &r.to_concept_id, &r.relation)?
                .unwrap_or_else(|| r.source.clone());

        // 3. 模型权威计算置信度（多源佐证提升）+ 状态（剪枝 / 待复核 / 生效）
        //    单源 mined 边 → pending（召回排除，待人工复核）；多源达门槛或人工/LLM 来源 → active
        let confidence = confidence::combine_confidence(&edge_source, corroborations);
        let status = if confidence::should_prune(&edge_source, confidence) {
            "pruned"
        } else if confidence::should_auto_activate(&edge_source, corroborations) {
            "active"
        } else {
            "pending"
        };

        let snapshot = serde_json::to_string(&serde_json::json!({
            "fromConceptId": r.from_concept_id, "toConceptId": r.to_concept_id,
            "relation": r.relation, "confidence": confidence, "source": edge_source,
            "sourceSide": r.source_side, "sourceRef": r.source_ref,
            "corroborations": corroborations, "status": status
        }))
        .ok();

        // 4. 读旧值：判断 create / update / unchanged（M4 P1 版本管理）
        let old = tx.query_row(
            "SELECT confidence, source, COALESCE(source_side, 'standard'), COALESCE(status, 'active'), COALESCE(corroborations, 1) FROM concept_relations WHERE from_concept_id = ?1 AND to_concept_id = ?2 AND relation = ?3",
            rusqlite::params![r.from_concept_id, r.to_concept_id, r.relation],
            |row| Ok((row.get::<_, f64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, i64>(4)?)),
        );
        match old {
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                // 新建：version=1
                tx.execute(
                    "INSERT INTO concept_relations (from_concept_id, to_concept_id, relation, confidence, source, source_side, source_ref, status, corroborations, last_confirmed_at, version, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, datetime('now'), 1, datetime('now'))",
                    rusqlite::params![r.from_concept_id, r.to_concept_id, r.relation, confidence, edge_source, r.source_side, r.source_ref, status, corroborations],
                )
                .map_err(|e| e.to_string())?;
                record_ontology_provenance(
                    &tx,
                    "relation",
                    &target_ref,
                    "create",
                    Some(edge_source.as_str()),
                    None,
                    snapshot.as_deref(),
                )?;
            }
            Err(e) => return Err(e.to_string()),
            Ok((oconf, osource, oside, ostatus, ocorr)) => {
                let changed = (oconf - confidence).abs() > 1e-9
                    || osource != edge_source
                    || oside != r.source_side
                    || ostatus != status
                    || ocorr != corroborations;
                if changed {
                    // 实质变更：version+1，刷新 last_confirmed_at
                    tx.execute(
                        "UPDATE concept_relations SET confidence=?4, source=?5, source_side=?6, source_ref=?7, status=?8, corroborations=?9, last_confirmed_at=datetime('now'), version=version+1, updated_at=datetime('now') WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation=?3",
                        rusqlite::params![r.from_concept_id, r.to_concept_id, r.relation, confidence, edge_source, r.source_side, r.source_ref, status, corroborations],
                    )
                    .map_err(|e| e.to_string())?;
                    record_ontology_provenance(
                        &tx,
                        "relation",
                        &target_ref,
                        "update",
                        Some(edge_source.as_str()),
                        None,
                        snapshot.as_deref(),
                    )?;
                }
                // unchanged → 跳过（不增 version、不记 provenance）
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(relations.len())
}

/// 登记一条边的来源佐证（concept_relation_sources 去重 upsert），返回该边当前独立来源数。
/// 独立来源 = 不同 (source_side, source_ref) 组合；同一文档重复标引只算一次。
fn register_relation_source(
    tx: &rusqlite::Transaction,
    from: &str,
    to: &str,
    relation: &str,
    source: &str,
    source_side: &str,
    source_ref: &str,
) -> Result<i64, String> {
    tx.execute(
        "INSERT INTO concept_relation_sources (from_concept_id, to_concept_id, relation, source, source_side, source_ref, first_seen_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'), datetime('now'))
         ON CONFLICT(from_concept_id, to_concept_id, relation, source_side, source_ref)
         DO UPDATE SET last_seen_at = datetime('now')",
        rusqlite::params![from, to, relation, source, source_side, source_ref],
    )
    .map_err(|e| e.to_string())?;
    tx.query_row(
        "SELECT COUNT(*) FROM concept_relation_sources WHERE from_concept_id = ?1 AND to_concept_id = ?2 AND relation = ?3",
        rusqlite::params![from, to, relation],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

/// 取该边所有来源中的最高优先级来源（manual > review > llm > mined）；无来源时 None。
fn best_relation_source(
    tx: &rusqlite::Transaction,
    from: &str,
    to: &str,
    relation: &str,
) -> Result<Option<String>, String> {
    use crate::db::ontology::confidence;
    let mut stmt = tx
        .prepare(
            "SELECT source FROM concept_relation_sources WHERE from_concept_id = ?1 AND to_concept_id = ?2 AND relation = ?3",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![from, to, relation], |r| {
            r.get::<_, String>(0)
        })
        .map_err(|e| e.to_string())?;
    let mut best: Option<String> = None;
    let mut best_prio: i32 = -1;
    for row in rows {
        let s = row.map_err(|e| e.to_string())?;
        let prio = confidence::source_priority(&s);
        if prio > best_prio {
            best_prio = prio;
            best = Some(s);
        }
    }
    Ok(best)
}

/// 删除单条概念横向关系
pub fn delete_concept_relation_impl(
    conn: &rusqlite::Connection,
    from_concept_id: String,
    to_concept_id: String,
    relation: String,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM concept_relations WHERE from_concept_id = ?1 AND to_concept_id = ?2 AND relation = ?3",
        rusqlite::params![from_concept_id, to_concept_id, relation],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 人工确认一条待复核（pending）关系边：升级为 active + source=manual（confidence=1.0，不衰减不剪枝）。
/// 同时登记一条 manual 来源佐证，使后续挖掘/优化重算（best_relation_source 取最高优先级来源）不会把它打回 pending。
pub fn accept_concept_relation_impl(
    conn: &mut rusqlite::Connection,
    from_concept_id: &str,
    to_concept_id: &str,
    relation: &str,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    // 登记 manual 来源（source_ref 空 = 人工，无具体文档），使 best_relation_source 恒为 manual
    register_relation_source(
        &tx,
        from_concept_id,
        to_concept_id,
        relation,
        "manual",
        "manual",
        "",
    )?;
    tx.execute(
        "UPDATE concept_relations SET source='manual', confidence=1.0, status='active', last_confirmed_at=datetime('now'), version=version+1, updated_at=datetime('now') WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation=?3",
        rusqlite::params![from_concept_id, to_concept_id, relation],
    )
    .map_err(|e| e.to_string())?;
    record_ontology_provenance(
        &tx,
        "relation",
        &format!("{}|{}|{}", from_concept_id, to_concept_id, relation),
        "update",
        Some("manual"),
        Some("accept: pending→active"),
        None,
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// 人工驳回一条关系边：删除该边及其来源佐证（干净移除，召回立即排除）。
/// 若后续挖掘再次发现同一对，会重新以 pending 出现（新数据可能使其成立），由人工再判。
pub fn reject_concept_relation_impl(
    conn: &rusqlite::Connection,
    from_concept_id: &str,
    to_concept_id: &str,
    relation: &str,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM concept_relations WHERE from_concept_id = ?1 AND to_concept_id = ?2 AND relation = ?3",
        rusqlite::params![from_concept_id, to_concept_id, relation],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM concept_relation_sources WHERE from_concept_id = ?1 AND to_concept_id = ?2 AND relation = ?3",
        rusqlite::params![from_concept_id, to_concept_id, relation],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 一键回滚：清除所有**尚未人工确认**的自动挖掘边（source='mined'）及其来源佐证。
/// 已被人工 accept 的边（source 已升为 manual）不受影响。返回清除的边数。
pub fn clear_mined_edges_impl(conn: &rusqlite::Connection) -> Result<i64, String> {
    let n = conn
        .execute("DELETE FROM concept_relations WHERE source = 'mined'", [])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM concept_relation_sources WHERE source = 'mined'",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(n as i64)
}

/// 剪枝（WP-2 置信度治理）：把**有效**置信度（时间衰减后）低于阈值的非 manual 边
/// 标记为 status='pruned'（召回时排除）。manual 边永不剪。已剪枝的边跳过（幂等）。
/// 返回本次新剪枝的边数。
///
/// 有效置信度 = decay(source, confidence, age_days)，age_days 由 last_confirmed_at
/// 用 SQLite julianday 差值算出（NULL 视为 0，不衰减）。
pub fn prune_low_confidence_edges_impl(conn: &mut rusqlite::Connection) -> Result<i64, String> {
    use crate::db::ontology::confidence;
    let mut stmt = conn
        .prepare(
            "SELECT from_concept_id, to_concept_id, relation,
                    COALESCE(confidence, 0.7), COALESCE(source, 'llm'), COALESCE(status, 'active'),
                    CASE WHEN last_confirmed_at IS NULL THEN 0.0
                         ELSE MAX(0.0, (julianday('now') - julianday(last_confirmed_at))) END
             FROM concept_relations",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, f64>(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let collected: Vec<_> = rows
        .map(|r| r.map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, String>>()?;

    let mut pruned = 0i64;
    for (from, to, relation, confidence, source, status, age_days) in collected {
        if status == "pruned" {
            continue; // 已剪枝，跳过（幂等）
        }
        let effective = confidence::decay(&source, confidence, age_days);
        if confidence::should_prune(&source, effective) {
            conn.execute(
                "UPDATE concept_relations SET status='pruned', updated_at=datetime('now') WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation=?3",
                rusqlite::params![from, to, relation],
            )
            .map_err(|e| e.to_string())?;
            pruned += 1;
        }
    }
    Ok(pruned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;

    fn fresh_conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn
    }

    fn add_concept(conn: &rusqlite::Connection, id: &str) {
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, aliases) VALUES (?1, ?2, NULL)",
            rusqlite::params![id, id],
        )
        .unwrap();
    }

    fn mined_edge(from: &str, to: &str, source_ref: &str) -> ConceptRelation {
        ConceptRelation {
            from_concept_id: from.into(),
            to_concept_id: to.into(),
            relation: "equal".into(),
            source: "mined".into(),
            source_ref: source_ref.into(),
            ..Default::default()
        }
    }

    /// 单源 mined 边 → pending（不自动生效，召回排除）
    #[test]
    fn single_source_mined_edge_is_pending() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a");
        add_concept(&conn, "c-b");
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:alias")])
            .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].status, "pending");
        assert_eq!(rels[0].corroborations, 1);
    }

    /// 多源（≥2 独立来源）mined 边 → active（自动生效）
    #[test]
    fn multi_source_mined_edge_is_active() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a");
        add_concept(&conn, "c-b");
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:cooccur:s1")])
            .unwrap();
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:cooccur:s2")])
            .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].corroborations, 2);
        assert_eq!(rels[0].status, "active");
    }

    /// 人工 accept：pending → active + source=manual + confidence=1.0
    #[test]
    fn accept_promotes_pending_to_manual_active() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a");
        add_concept(&conn, "c-b");
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:alias")])
            .unwrap();
        accept_concept_relation_impl(&mut conn, "c-a", "c-b", "equal").unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels[0].status, "active");
        assert_eq!(rels[0].source, "manual");
        assert!((rels[0].confidence - 1.0).abs() < 1e-9);
    }

    /// accept 后再挖掘一次（同源）不会打回 pending（manual 来源优先级最高）
    #[test]
    fn accept_survives_remining() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a");
        add_concept(&conn, "c-b");
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:alias")])
            .unwrap();
        accept_concept_relation_impl(&mut conn, "c-a", "c-b", "equal").unwrap();
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:alias")])
            .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels[0].source, "manual");
        assert_eq!(rels[0].status, "active");
    }

    /// reject：删除边 + 来源佐证
    #[test]
    fn reject_deletes_edge_and_sources() {
        let mut conn = fresh_conn();
        add_concept(&conn, "c-a");
        add_concept(&conn, "c-b");
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:alias")])
            .unwrap();
        reject_concept_relation_impl(&conn, "c-a", "c-b", "equal").unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert!(rels.is_empty());
    }

    /// clear_mined_edges：只清 source='mined'（未确认），保留已 accept 的（manual）
    #[test]
    fn clear_mined_edges_keeps_accepted() {
        let mut conn = fresh_conn();
        for id in ["c-a", "c-b", "c-c", "c-d"] {
            add_concept(&conn, id);
        }
        // 边1：mined（未确认）
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-a", "c-b", "mine:alias")])
            .unwrap();
        // 边2：mined 后 accept（→ manual）
        save_concept_relations_impl(&mut conn, vec![mined_edge("c-c", "c-d", "mine:alias")])
            .unwrap();
        accept_concept_relation_impl(&mut conn, "c-c", "c-d", "equal").unwrap();

        let n = clear_mined_edges_impl(&conn).unwrap();
        assert_eq!(n, 1); // 只清未确认的 mined 边
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].source, "manual"); // 已 accept 的保留
    }
}
