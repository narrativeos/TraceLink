// ============================================================================
// Ontology: 本体（动态概念树 + 属性 + 标准/报告本体标引）
// ----------------------------------------------------------------------------
// 概念树由 LLM 标引时动态生长（无预置种子）：
//   - ontology_concepts：概念节点（parent_id 表达上下级，aliases 用于实体对齐）
//   - ontology_properties：属性定义（value_type: enum / ordered_enum / range / text）
//   - standard_ontology / report_ontology：标准/报告 → 概念 + 属性值 的标引
// property_id 用空串 '' 作哨兵（纯概念、无属性约束），避免 NULL 进复合主键。
// ============================================================================
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 版本默认值（M4 P1）：新建概念/关系 version=1
fn default_version() -> i64 {
    1
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OntologyConcept {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Option<String>, // JSON array 字符串
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub description: Option<String>, // 一句话定义（≤30字），提升 LLM 对齐准确率
    #[serde(default)]
    pub created_at: Option<String>,
    /// 版本（M4 P1）：每次实质变更 +1（新建=1）
    #[serde(default = "default_version")]
    pub version: i64,
    /// 最后修改时间（M4 P1）
    #[serde(default)]
    pub updated_at: Option<String>,
}

/// 本体变更溯源（M4 P1）：谁/何时/为何/变更内容（类似 review_provenance）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OntologyProvenance {
    pub id: String,
    /// concept | relation
    pub target_type: String,
    /// concept id，或 relation 的 "from|to|relation"
    pub target_ref: String,
    /// create | update | delete
    pub action: String,
    /// 谁：llm / manual / review
    #[serde(default)]
    pub actor: Option<String>,
    /// 为何（可选）
    #[serde(default)]
    pub note: Option<String>,
    /// 变更内容快照（JSON）
    #[serde(default)]
    pub snapshot: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OntologyProperty {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub value_type: Option<String>,
    #[serde(default)]
    pub values: Option<String>, // JSON array 字符串（有序值/枚举值）
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

/// 标准/报告本体标引行：一个概念 + 可选属性约束（property_id 为空 = 纯概念）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OntologyEntry {
    pub concept_id: String,
    #[serde(default)]
    pub property_id: Option<String>, // None → ''
    #[serde(default)]
    pub property_value: Option<String>,
}

/// 概念标引引用：某概念被哪个标准/报告标引（含属性值），用于概念详情展示 + 标引统计
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConceptReference {
    pub source_type: String, // "standard" | "report"
    pub source_id: String,
    pub source_name: String,
    #[serde(default)]
    pub property_id: Option<String>,
    #[serde(default)]
    pub property_value: Option<String>,
}

// ---- 概念 ----

/// 记录本体变更溯源（M4 P1）：谁/何时/变更内容。id 用 randomblob 生成（避免 uuid 依赖）。
fn record_ontology_provenance(
    tx: &rusqlite::Transaction,
    target_type: &str,
    target_ref: &str,
    action: &str,
    actor: Option<&str>,
    note: Option<&str>,
    snapshot: Option<&str>,
) -> Result<(), String> {
    let id: String = tx
        .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO ontology_provenance (id, target_type, target_ref, action, actor, note, snapshot)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![id, target_type, target_ref, action, actor, note, snapshot],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn upsert_ontology_concepts_impl(
    conn: &mut rusqlite::Connection,
    concepts: Vec<OntologyConcept>,
) -> Result<usize, String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut n = 0;
    for c in &concepts {
        let snapshot = serde_json::to_string(&serde_json::json!({
            "name": c.name, "aliases": c.aliases, "parentId": c.parent_id,
            "kind": c.kind, "source": c.source, "description": c.description
        }))
        .ok();
        // 读旧值：判断 create / update / unchanged（M4 P1 版本管理）
        let old = tx.query_row(
            "SELECT name, aliases, parent_id, kind, source, description FROM ontology_concepts WHERE id = ?1",
            rusqlite::params![c.id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?)),
        );
        match old {
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                // 新建：version=1
                tx.execute(
                    "INSERT INTO ontology_concepts (id, name, aliases, parent_id, kind, source, description, version, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, datetime('now'))",
                    rusqlite::params![c.id, c.name, c.aliases, c.parent_id, c.kind, c.source, c.description],
                )
                .map_err(|e| e.to_string())?;
                record_ontology_provenance(
                    &tx,
                    "concept",
                    &c.id,
                    "create",
                    c.source.as_deref(),
                    None,
                    snapshot.as_deref(),
                )?;
            }
            Err(e) => return Err(e.to_string()),
            Ok((oname, oaliases, oparent, okind, osource, odesc)) => {
                let changed = oname != c.name
                    || oaliases != c.aliases
                    || oparent != c.parent_id
                    || okind != c.kind
                    || osource != c.source
                    || odesc != c.description;
                if changed {
                    // 实质变更：version+1（保留 created_at）
                    tx.execute(
                        "UPDATE ontology_concepts SET name=?2, aliases=?3, parent_id=?4, kind=?5, source=?6, description=?7, version=version+1, updated_at=datetime('now') WHERE id=?1",
                        rusqlite::params![c.id, c.name, c.aliases, c.parent_id, c.kind, c.source, c.description],
                    )
                    .map_err(|e| e.to_string())?;
                    record_ontology_provenance(
                        &tx,
                        "concept",
                        &c.id,
                        "update",
                        c.source.as_deref(),
                        None,
                        snapshot.as_deref(),
                    )?;
                }
                // unchanged → 跳过（不增 version、不记 provenance，避免幂等重导入噪声）
            }
        }
        n += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

pub fn delete_ontology_concept_impl(
    conn: &mut rusqlite::Connection,
    id: String,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    // 读旧值（用于 provenance 快照）
    let old = tx.query_row(
        "SELECT name, aliases, parent_id, kind, source, description FROM ontology_concepts WHERE id = ?1",
        rusqlite::params![id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?)),
    );
    match old {
        Ok((oname, oaliases, oparent, okind, osource, odesc)) => {
            let snapshot = serde_json::to_string(&serde_json::json!({
                "name": oname, "aliases": oaliases, "parentId": oparent,
                "kind": okind, "source": osource, "description": odesc
            }))
            .ok();
            tx.execute(
                "DELETE FROM ontology_concepts WHERE id = ?1",
                rusqlite::params![id],
            )
            .map_err(|e| e.to_string())?;
            record_ontology_provenance(
                &tx,
                "concept",
                &id,
                "delete",
                osource.as_deref(),
                None,
                snapshot.as_deref(),
            )?;
        }
        Err(rusqlite::Error::QueryReturnedNoRows) => { /* 不存在，忽略 */ }
        Err(e) => return Err(e.to_string()),
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

// ---- 属性 ----

// ---- 本体标引规划（WP-09 B1 收敛）----

// ---- 标准本体标引 ----

// ---- 报告本体标引 ----

/// 读取标准本体标引（conn 版，供编排层使用）→ [{conceptId, propertyId?, propertyValue}]
pub fn get_standard_ontology_conn(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = conn
        .prepare("SELECT concept_id, property_id, property_value FROM standard_ontology WHERE standard_id = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |row| {
            let pid: String = row.get(1)?;
            Ok((row.get::<_, String>(0)?, pid, row.get::<_, String>(2)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        let (cid, pid, pv) = r.map_err(|e| e.to_string())?;
        let mut e = serde_json::json!({ "conceptId": cid, "propertyValue": pv });
        if !pid.is_empty() {
            e["propertyId"] = serde_json::json!(pid);
        }
        out.push(e);
    }
    Ok(out)
}

/// 读取报告本体标引（conn 版，供编排层使用）→ [{conceptId, propertyId?, propertyValue}]
pub fn get_report_ontology_conn(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = conn
        .prepare("SELECT concept_id, property_id, property_value FROM report_ontology WHERE report_id = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![report_id], |row| {
            let pid: String = row.get(1)?;
            Ok((
                row.get::<_, String>(0)?,
                pid,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        let (cid, pid, pv) = r.map_err(|e| e.to_string())?;
        let mut e = serde_json::json!({ "conceptId": cid, "propertyValue": pv });
        if !pid.is_empty() {
            e["propertyId"] = serde_json::json!(pid);
        }
        out.push(e);
    }
    Ok(out)
}

// ---- 概念标引引用 + 合并 ----

/// 列出某概念的所有标引引用（哪些标准/报告标引了它，含属性值）。
/// 用于概念详情展示 + 标引统计（前端按 source_type 分组计数）。
pub fn get_concept_references_impl(
    conn: &rusqlite::Connection,
    concept_id: &str,
) -> Result<Vec<ConceptReference>, String> {
    let mut out = Vec::new();
    // 标准标引
    {
        let mut stmt = conn
            .prepare(
                "SELECT so.standard_id, COALESCE(s.standard_no, so.standard_id), so.property_id, so.property_value
                 FROM standard_ontology so LEFT JOIN standards s ON s.standard_id = so.standard_id
                 WHERE so.concept_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params![concept_id], |row| {
                let pid: String = row.get(2)?;
                Ok(ConceptReference {
                    source_type: "standard".to_string(),
                    source_id: row.get(0)?,
                    source_name: row.get(1)?,
                    property_id: if pid.is_empty() { None } else { Some(pid) },
                    property_value: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
    }
    // 报告标引
    {
        let mut stmt = conn
            .prepare(
                "SELECT ro.report_id, COALESCE(r.report_no, ro.report_id), ro.property_id, ro.property_value
                 FROM report_ontology ro LEFT JOIN reports r ON r.report_id = ro.report_id
                 WHERE ro.concept_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params![concept_id], |row| {
                let pid: String = row.get(2)?;
                Ok(ConceptReference {
                    source_type: "report".to_string(),
                    source_id: row.get(0)?,
                    source_name: row.get(1)?,
                    property_id: if pid.is_empty() { None } else { Some(pid) },
                    property_value: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
    }
    // 章节标引（L3）
    {
        let mut stmt = conn
            .prepare(
                "SELECT co.standard_id, sc.chapter_id, COALESCE(s.standard_no, co.standard_id)
                 FROM chapter_ontology co
                 LEFT JOIN standard_chapters sc ON sc.standard_id = co.standard_id AND sc.chapter_id = co.chapter_id
                 LEFT JOIN standards s ON s.standard_id = co.standard_id
                 WHERE co.concept_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params![concept_id], |row| {
                Ok(ConceptReference {
                    source_type: "chapter".to_string(),
                    source_id: format!("{}/{}", row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                    source_name: row.get(2)?,
                    property_id: None,
                    property_value: None,
                })
            })
            .map_err(|e| e.to_string())?;
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
    }
    // 条款标引（L4）
    {
        let mut stmt = conn
            .prepare(
                "SELECT co.standard_id, co.clause_id, COALESCE(s.standard_no, co.standard_id), co.property_id, co.property_value
                 FROM clause_ontology co
                 LEFT JOIN standards s ON s.standard_id = co.standard_id
                 WHERE co.concept_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params![concept_id], |row| {
                let pid: String = row.get(3)?;
                Ok(ConceptReference {
                    source_type: "clause".to_string(),
                    source_id: format!("{}/{}", row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                    source_name: row.get(2)?,
                    property_id: if pid.is_empty() { None } else { Some(pid) },
                    property_value: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
    }
    // 检测项标引（L5）
    {
        let mut stmt = conn
            .prepare(
                "SELECT io.item_id, COALESCE(r.report_no, io.item_id)
                 FROM item_ontology io
                 LEFT JOIN report_items ri ON ri.item_id = io.item_id
                 LEFT JOIN reports r ON r.report_id = ri.report_id
                 WHERE io.concept_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params![concept_id], |row| {
                Ok(ConceptReference {
                    source_type: "item".to_string(),
                    source_id: row.get(0)?,
                    source_name: row.get(1)?,
                    property_id: None,
                    property_value: None,
                })
            })
            .map_err(|e| e.to_string())?;
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
    }
    Ok(out)
}

pub mod confidence;
pub mod relations;
pub mod review;

pub use relations::*;
pub use review::*;

// ---- 层级本体（v15）：章节 / 条款 / 检测项 / 引用边 ----

/// 章节（一等公民）+ 其主题概念
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StandardChapter {
    pub chapter_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    /// declared | inherited（declared 才参与章节级硬门控）
    #[serde(default)]
    pub scope_source: Option<String>,
    /// 层级（1=章，2=节）
    #[serde(default = "default_chapter_level")]
    pub level: i32,
    /// 文档序（导入时按条款出现顺序编号，0=未排序）
    #[serde(default)]
    pub seq: i32,
    /// 该章条款总数
    #[serde(default)]
    pub clause_count: i32,
    /// 该章可检测条款数
    #[serde(default)]
    pub testable_count: i32,
    /// 章节是否可检（1=可检，0=不可检）
    #[serde(default)]
    pub is_testable: i32,
    /// 可检模式：'clause'=条款级 / 'chapter'=章节级（整体） / 'none'=不可检
    #[serde(default)]
    pub test_mode: String,
    /// 章节角色：scope/normative_refs/terms/test/inspection/appendix/design/general
    #[serde(default)]
    pub chapter_role: Option<String>,
    #[serde(default)]
    pub concepts: Vec<OntologyEntry>,
}

fn default_chapter_level() -> i32 {
    1
}

/// 条款级标引行（含概念/属性名，供 UI chips）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ClauseOntologyRow {
    pub clause_id: String,
    pub concept_id: String,
    #[serde(default)]
    pub concept_name: Option<String>,
    #[serde(default)]
    pub property_id: Option<String>,
    #[serde(default)]
    pub property_name: Option<String>,
    #[serde(default)]
    pub property_value: Option<String>,
    #[serde(default)]
    pub relation: Option<String>,
}

/// 检测项级标引行（measures 边）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ItemOntologyRow {
    pub item_id: String,
    #[serde(default)]
    pub item_name: Option<String>,
    pub concept_id: String,
    #[serde(default)]
    pub concept_name: Option<String>,
    #[serde(default)]
    pub property_name: Option<String>,
    #[serde(default)]
    pub relation: Option<String>,
}

/// 条款引用边（references；语义边 v2）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ClauseRelation {
    pub from_clause_id: String,
    pub to_clause_id: String,
    #[serde(default)]
    pub relation: Option<String>,
}

// ============================================================================
// conn 版加载器（对齐流水线复用 &Connection；与 State 版同查询，返回 Value）
// ============================================================================

/// 本体快照（concepts + properties）→ Value {concepts, properties}（匹配阶段一次性加载）
pub fn list_ontology_snapshot_conn(conn: &rusqlite::Connection) -> Result<Value, String> {
    let mut cstmt = conn
        .prepare("SELECT id, name, aliases, parent_id, kind, source, description, created_at, version, updated_at FROM ontology_concepts ORDER BY name")
        .map_err(|e| e.to_string())?;
    let crows = cstmt
        .query_map([], |r| {
            Ok(OntologyConcept {
                id: r.get(0)?,
                name: r.get(1)?,
                aliases: r.get(2)?,
                parent_id: r.get(3)?,
                kind: r.get(4)?,
                source: r.get(5)?,
                description: r.get(6)?,
                created_at: Some(r.get(7)?),
                version: r.get(8)?,
                updated_at: Some(r.get(9)?),
            })
        })
        .map_err(|e| e.to_string())?;
    let mut concepts = Vec::new();
    for r in crows {
        concepts.push(r.map_err(|e| e.to_string())?);
    }
    let mut pstmt = conn
        .prepare("SELECT id, name, value_type, \"values\", unit, created_at FROM ontology_properties ORDER BY name")
        .map_err(|e| e.to_string())?;
    let prows = pstmt
        .query_map([], |r| {
            Ok(OntologyProperty {
                id: r.get(0)?,
                name: r.get(1)?,
                value_type: r.get(2)?,
                values: r.get(3)?,
                unit: r.get(4)?,
                created_at: Some(r.get(5)?),
            })
        })
        .map_err(|e| e.to_string())?;
    let mut properties = Vec::new();
    for r in prows {
        properties.push(r.map_err(|e| e.to_string())?);
    }
    Ok(json!({ "concepts": concepts, "properties": properties }))
}

/// 标准章节（scope/scope_source/概念）→ Value 数组（章节级门控数据）
#[allow(clippy::type_complexity)]
pub fn get_standard_chapters_conn(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<Value, String> {
    let mut stmt = conn
        .prepare(
            "SELECT chapter_id, title, scope, scope_source, level, seq, clause_count, testable_count, is_testable, test_mode, chapter_role
             FROM standard_chapters WHERE standard_id = ?1 ORDER BY seq, chapter_id",
        )
        .map_err(|e| e.to_string())?;
    #[allow(clippy::type_complexity)]
    let chapters: Vec<(
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        i32,
        i32,
        i32,
        i32,
        i32,
        String,
        Option<String>,
    )> = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let mut out = Vec::new();
    for (
        cid,
        title,
        scope,
        scope_source,
        level,
        seq,
        clause_count,
        testable_count,
        is_testable,
        test_mode,
        chapter_role,
    ) in chapters
    {
        let mut cstmt = conn
            .prepare("SELECT co.concept_id FROM chapter_ontology co WHERE co.standard_id = ?1 AND co.chapter_id = ?2")
            .map_err(|e| e.to_string())?;
        let concepts: Vec<OntologyEntry> = cstmt
            .query_map(rusqlite::params![standard_id, cid], |r| {
                Ok(OntologyEntry {
                    concept_id: r.get(0)?,
                    property_id: None,
                    property_value: None,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        out.push(StandardChapter {
            chapter_id: cid,
            title,
            scope,
            scope_source,
            level,
            seq,
            clause_count,
            testable_count,
            is_testable,
            test_mode,
            chapter_role,
            concepts,
        });
    }
    serde_json::to_value(out).map_err(|e| e.to_string())
}

/// 条款级标引（L4）→ Value 数组
pub fn get_clause_ontology_conn(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<Value, String> {
    let mut stmt = conn
        .prepare(
            "SELECT co.clause_id, co.concept_id, oc.name, co.property_id, op.name, co.property_value, co.relation
             FROM clause_ontology co
             LEFT JOIN ontology_concepts oc ON oc.id = co.concept_id
             LEFT JOIN ontology_properties op ON op.id = co.property_id
             WHERE co.standard_id = ?1 ORDER BY co.clause_id, oc.name",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            let pid: String = r.get(3)?;
            Ok(ClauseOntologyRow {
                clause_id: r.get(0)?,
                concept_id: r.get(1)?,
                concept_name: r.get(2)?,
                property_id: if pid.is_empty() { None } else { Some(pid) },
                property_name: r.get(4)?,
                property_value: r.get(5)?,
                relation: r.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    serde_json::to_value(out).map_err(|e| e.to_string())
}

/// 检测项级标引（L5 measures）→ Value 数组
pub fn get_item_ontology_conn(
    conn: &rusqlite::Connection,
    report_id: &str,
) -> Result<Value, String> {
    let mut stmt = conn
        .prepare(
            "SELECT io.item_id, ri.name, io.concept_id, oc.name, op.name, io.relation
             FROM item_ontology io
             LEFT JOIN report_items ri ON ri.item_id = io.item_id
             LEFT JOIN ontology_concepts oc ON oc.id = io.concept_id
             LEFT JOIN ontology_properties op ON op.id = io.property_id
             WHERE ri.report_id = ?1 ORDER BY ri.name, oc.name",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![report_id], |r| {
            Ok(ItemOntologyRow {
                item_id: r.get(0)?,
                item_name: r.get(1)?,
                concept_id: r.get(2)?,
                concept_name: r.get(3)?,
                property_name: r.get(4)?,
                relation: r.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    serde_json::to_value(out).map_err(|e| e.to_string())
}

/// 条款引用边（L6 references）→ Value 数组
pub fn get_clause_relations_conn(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<Value, String> {
    let mut stmt = conn
        .prepare("SELECT from_clause_id, to_clause_id, relation FROM clause_relations WHERE standard_id = ?1 ORDER BY from_clause_id, to_clause_id")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            Ok(ClauseRelation {
                from_clause_id: r.get(0)?,
                to_clause_id: r.get(1)?,
                relation: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    serde_json::to_value(out).map_err(|e| e.to_string())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn list_ontology_concepts_impl(
    db: &crate::db::DbState,
) -> Result<Vec<OntologyConcept>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare("SELECT id, name, aliases, parent_id, kind, source, description, created_at, version, updated_at FROM ontology_concepts ORDER BY name")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(OntologyConcept {
                id: row.get(0)?,
                name: row.get(1)?,
                aliases: row.get(2)?,
                parent_id: row.get(3)?,
                kind: row.get(4)?,
                source: row.get(5)?,
                description: row.get(6)?,
                created_at: Some(row.get(7)?),
                version: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn list_ontology_properties_impl(
    db: &crate::db::DbState,
) -> Result<Vec<OntologyProperty>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare("SELECT id, name, value_type, \"values\", unit, created_at FROM ontology_properties ORDER BY name")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(OntologyProperty {
                id: row.get(0)?,
                name: row.get(1)?,
                value_type: row.get(2)?,
                values: row.get(3)?,
                unit: row.get(4)?,
                created_at: Some(row.get(5)?),
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn upsert_ontology_properties_impl(
    db: &crate::db::DbState,
    properties: Vec<OntologyProperty>,
) -> Result<usize, String> {
    let state = db;
    let mut conn = state.lock();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut n = 0;
    for p in &properties {
        tx.execute(
            "INSERT OR REPLACE INTO ontology_properties (id, name, value_type, \"values\", unit)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![p.id, p.name, p.value_type, p.values, p.unit],
        )
        .map_err(|e| e.to_string())?;
        n += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn delete_ontology_property_impl(db: &crate::db::DbState, id: String) -> Result<(), String> {
    let state = db;
    let conn = state.lock();
    conn.execute(
        "DELETE FROM ontology_properties WHERE id = ?1",
        rusqlite::params![id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn plan_scope_ontology_impl(
    db: &crate::db::DbState,
    scope: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let state = db;
    let conn = state.lock();
    let existing: Vec<Value> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, name, aliases, parent_id, kind, description FROM ontology_concepts",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "aliases": r.get::<_, Option<String>>(2)?,
                    "parentId": r.get::<_, Option<String>>(3)?,
                    "kind": r.get::<_, Option<String>>(4)?,
                    "description": r.get::<_, Option<String>>(5)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|x| x.ok()).collect()
    };
    let (to_upsert, properties, entries, relations) =
        crate::import::scope::plan_ontology(&existing, &scope);
    Ok(json!({
        "toUpsert": to_upsert,
        "properties": properties,
        "entries": entries,
        "relations": relations,
    }))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn save_standard_ontology_impl(
    db: &crate::db::DbState,
    standard_id: String,
    entries: Vec<OntologyEntry>,
) -> Result<usize, String> {
    let state = db;
    let mut conn = state.lock();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM standard_ontology WHERE standard_id = ?1",
        rusqlite::params![standard_id],
    )
    .map_err(|e| e.to_string())?;
    let mut n = 0;
    for e in &entries {
        let pid = e.property_id.clone().unwrap_or_default();
        tx.execute(
            "INSERT OR REPLACE INTO standard_ontology (standard_id, concept_id, property_id, property_value)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![standard_id, e.concept_id, pid, e.property_value],
        )
        .map_err(|e| e.to_string())?;
        n += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn get_standard_ontology_impl(
    db: &crate::db::DbState,
    standard_id: String,
) -> Result<Vec<OntologyEntry>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare("SELECT concept_id, property_id, property_value FROM standard_ontology WHERE standard_id = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |row| {
            let pid: String = row.get(1)?;
            Ok(OntologyEntry {
                concept_id: row.get(0)?,
                property_id: if pid.is_empty() { None } else { Some(pid) },
                property_value: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn save_report_ontology_impl(
    db: &crate::db::DbState,
    report_id: String,
    entries: Vec<OntologyEntry>,
) -> Result<usize, String> {
    let state = db;
    let mut conn = state.lock();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM report_ontology WHERE report_id = ?1",
        rusqlite::params![report_id],
    )
    .map_err(|e| e.to_string())?;
    let mut n = 0;
    for e in &entries {
        let pid = e.property_id.clone().unwrap_or_default();
        tx.execute(
            "INSERT OR REPLACE INTO report_ontology (report_id, concept_id, property_id, property_value)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![report_id, e.concept_id, pid, e.property_value],
        )
        .map_err(|e| e.to_string())?;
        n += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn get_report_ontology_impl(
    db: &crate::db::DbState,
    report_id: String,
) -> Result<Vec<OntologyEntry>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare("SELECT concept_id, property_id, property_value FROM report_ontology WHERE report_id = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![report_id], |row| {
            let pid: String = row.get(1)?;
            Ok(OntologyEntry {
                concept_id: row.get(0)?,
                property_id: if pid.is_empty() { None } else { Some(pid) },
                property_value: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn get_standard_chapters_impl(
    db: &crate::db::DbState,
    standard_id: String,
) -> Result<Vec<StandardChapter>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare(
            "SELECT chapter_id, title, scope, scope_source, level, seq, clause_count, testable_count, is_testable, test_mode, chapter_role
             FROM standard_chapters
             WHERE standard_id = ?1 ORDER BY seq, chapter_id",
        )
        .map_err(|e| e.to_string())?;
    #[allow(clippy::type_complexity)]
    let chapters: Vec<(
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        i32,
        i32,
        i32,
        i32,
        i32,
        String,
        Option<String>,
    )> = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let mut out = Vec::new();
    for (
        cid,
        title,
        scope,
        scope_source,
        level,
        seq,
        clause_count,
        testable_count,
        is_testable,
        test_mode,
        chapter_role,
    ) in chapters
    {
        let mut cstmt = conn
            .prepare(
                "SELECT co.concept_id FROM chapter_ontology co
                 WHERE co.standard_id = ?1 AND co.chapter_id = ?2",
            )
            .map_err(|e| e.to_string())?;
        let concepts: Vec<OntologyEntry> = cstmt
            .query_map(rusqlite::params![standard_id, cid], |r| {
                Ok(OntologyEntry {
                    concept_id: r.get(0)?,
                    property_id: None,
                    property_value: None,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        out.push(StandardChapter {
            chapter_id: cid,
            title,
            scope,
            scope_source,
            level,
            seq,
            clause_count,
            testable_count,
            is_testable,
            test_mode,
            chapter_role,
            concepts,
        });
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn get_clause_ontology_impl(
    db: &crate::db::DbState,
    standard_id: String,
) -> Result<Vec<ClauseOntologyRow>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare(
            "SELECT co.clause_id, co.concept_id, oc.name, co.property_id, op.name, co.property_value, co.relation
             FROM clause_ontology co
             LEFT JOIN ontology_concepts oc ON oc.id = co.concept_id
             LEFT JOIN ontology_properties op ON op.id = co.property_id
             WHERE co.standard_id = ?1 ORDER BY co.clause_id, oc.name",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            let pid: String = r.get(3)?;
            Ok(ClauseOntologyRow {
                clause_id: r.get(0)?,
                concept_id: r.get(1)?,
                concept_name: r.get(2)?,
                property_id: if pid.is_empty() { None } else { Some(pid) },
                property_name: r.get(4)?,
                property_value: r.get(5)?,
                relation: r.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn get_item_ontology_impl(
    db: &crate::db::DbState,
    report_id: String,
) -> Result<Vec<ItemOntologyRow>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare(
            "SELECT io.item_id, ri.name, io.concept_id, oc.name, op.name, io.relation
             FROM item_ontology io
             LEFT JOIN report_items ri ON ri.item_id = io.item_id
             LEFT JOIN ontology_concepts oc ON oc.id = io.concept_id
             LEFT JOIN ontology_properties op ON op.id = io.property_id
             WHERE ri.report_id = ?1 ORDER BY ri.name, oc.name",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![report_id], |r| {
            Ok(ItemOntologyRow {
                item_id: r.get(0)?,
                item_name: r.get(1)?,
                concept_id: r.get(2)?,
                concept_name: r.get(3)?,
                property_name: r.get(4)?,
                relation: r.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/ontology.rs → impl）----
pub fn get_clause_relations_impl(
    db: &crate::db::DbState,
    standard_id: String,
) -> Result<Vec<ClauseRelation>, String> {
    let state = db;
    let conn = state.lock();
    let mut stmt = conn
        .prepare(
            "SELECT from_clause_id, to_clause_id, relation FROM clause_relations
             WHERE standard_id = ?1 ORDER BY from_clause_id, to_clause_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            Ok(ClauseRelation {
                from_clause_id: r.get(0)?,
                to_clause_id: r.get(1)?,
                relation: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;

    /// 复核反馈沉淀（A2 方向1）：确认映射按标引现状分情况沉淀（建边/已关联/补标引），驳回只记溯源；
    /// 概念边走粗 scope（standard_id），list_review_concept_links 按 scope 过滤（不合并概念）。
    #[test]
    fn test_save_review_feedback_roundtrip() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        // 概念：c1（主变）、c2（主变压器）、c3（绝缘油）—— 独立概念，不合并
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c1','主变')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c2','主变压器')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c3','绝缘油')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('3.1','s1','主变试验')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('3.2','s1','绝缘油试验')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name) VALUES ('i1','r1','主变压器变比')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name) VALUES ('i2','r1','绝缘油击穿')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name) VALUES ('i3','r1','主变绕组')",
            [],
        )
        .unwrap();

        // 情况 B：条款标引 c1、项标引 c2（不同概念）→ 建边（scope=s1，conf=1.0）
        conn.execute("INSERT INTO clause_ontology (standard_id, clause_id, concept_id, property_id, relation) VALUES ('s1','3.1','c1','','applies_to')", []).unwrap();
        conn.execute("INSERT INTO item_ontology (item_id, concept_id, property_id, relation) VALUES ('i1','c2','','measures')", []).unwrap();
        let res = save_review_feedback_impl(
            &mut conn,
            "a1",
            "s1",
            "3.1",
            Some("r1"),
            "i1",
            "confirm",
            Some("张三"),
            Some("此处主变指主变压器"),
        )
        .unwrap();
        assert_eq!(res.action_taken, "concept_link");
        assert_eq!(res.link_from.as_deref(), Some("c1"));
        assert_eq!(res.link_to.as_deref(), Some("c2"));
        let scope: String = conn.query_row("SELECT scope FROM review_concept_links WHERE from_concept_id='c1' AND to_concept_id='c2'", [], |r| r.get(0)).unwrap();
        assert_eq!(scope, "s1");
        // 溯源：target_type=concept_link，target_ref=c1->c2
        let ref_str: String = conn.query_row("SELECT target_ref FROM review_provenance WHERE action='confirm' AND target_type='concept_link'", [], |r| r.get(0)).unwrap();
        assert_eq!(ref_str, "c1->c2");
        // scope 过滤：s1 下可见，s_other 下不可见
        assert_eq!(
            list_review_concept_links_impl(&conn, "s1").unwrap().len(),
            1
        );
        assert_eq!(
            list_review_concept_links_impl(&conn, "s_other")
                .unwrap()
                .len(),
            0
        );

        // 情况 A：已有共同概念 c3 → 不建边（already_linked）
        conn.execute("INSERT INTO clause_ontology (standard_id, clause_id, concept_id, property_id, relation) VALUES ('s1','3.2','c3','','applies_to')", []).unwrap();
        conn.execute("INSERT INTO item_ontology (item_id, concept_id, property_id, relation) VALUES ('i2','c3','','measures')", []).unwrap();
        let res_a = save_review_feedback_impl(
            &mut conn,
            "a1",
            "s1",
            "3.2",
            Some("r1"),
            "i2",
            "confirm",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(res_a.action_taken, "already_linked");

        // 情况 C：项 i3 未标引、条款 3.1 标引 c1 → 补项标引到 c1（item_onto）
        let res_c = save_review_feedback_impl(
            &mut conn,
            "a1",
            "s1",
            "3.1",
            Some("r1"),
            "i3",
            "confirm",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(res_c.action_taken, "item_onto");
        assert_eq!(res_c.annotations, vec!["c1".to_string()]);
        let ic: String = conn
            .query_row(
                "SELECT concept_id FROM item_ontology WHERE item_id='i3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ic, "c1");

        // 驳回：只记溯源（不建边/不标引）
        let before_links: i64 = conn
            .query_row("SELECT COUNT(*) FROM review_concept_links", [], |r| {
                r.get(0)
            })
            .unwrap();
        let res_r = save_review_feedback_impl(
            &mut conn,
            "a1",
            "s1",
            "3.1",
            Some("r1"),
            "i1",
            "reject",
            Some("李四"),
            Some("该映射错误"),
        )
        .unwrap();
        assert_eq!(res_r.action_taken, "none");
        let after_links: i64 = conn
            .query_row("SELECT COUNT(*) FROM review_concept_links", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(before_links, after_links, "驳回不应建边");
        let rej: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM review_provenance WHERE action='reject'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rej, 1);
    }

    /// 复核反馈沉淀（A2 方向1 v2）：多标准重复确认 → scope 升级 global（跨标准通用）
    #[test]
    fn test_review_feedback_scope_upgrade() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c1','主变')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c2','主变压器')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s2','DL/T 2','标准2')", []).unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('3.1','s1','主变试验')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('4.1','s2','主变试验')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name) VALUES ('i1','r1','主变压器变比')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO clause_ontology (standard_id, clause_id, concept_id, property_id, relation) VALUES ('s1','3.1','c1','','applies_to')", []).unwrap();
        conn.execute("INSERT INTO clause_ontology (standard_id, clause_id, concept_id, property_id, relation) VALUES ('s2','4.1','c1','','applies_to')", []).unwrap();
        conn.execute("INSERT INTO item_ontology (item_id, concept_id, property_id, relation) VALUES ('i1','c2','','measures')", []).unwrap();

        // 首次确认（s1）→ scope=s1
        let r1 = save_review_feedback_impl(
            &mut conn,
            "a1",
            "s1",
            "3.1",
            Some("r1"),
            "i1",
            "confirm",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(r1.action_taken, "concept_link");
        let scope1: String = conn.query_row("SELECT scope FROM review_concept_links WHERE from_concept_id='c1' AND to_concept_id='c2'", [], |r| r.get(0)).unwrap();
        assert_eq!(scope1, "s1");

        // 同标准重复确认（s1）→ 仍 scope=s1（INSERT OR IGNORE，不升级、不产生多条边）
        let r1b = save_review_feedback_impl(
            &mut conn,
            "a2",
            "s1",
            "3.1",
            Some("r1"),
            "i1",
            "confirm",
            Some("张三"),
            None,
        )
        .unwrap();
        assert_eq!(r1b.action_taken, "concept_link");
        let n1: i64 = conn.query_row("SELECT COUNT(*) FROM review_concept_links WHERE from_concept_id='c1' AND to_concept_id='c2'", [], |r| r.get(0)).unwrap();
        assert_eq!(n1, 1, "同标准重复确认不应产生多条边");

        // 第二标准确认（s2）→ 升级 global（删 s1 边，建 global 边）
        let r2 = save_review_feedback_impl(
            &mut conn,
            "a3",
            "s2",
            "4.1",
            Some("r1"),
            "i1",
            "confirm",
            Some("李四"),
            None,
        )
        .unwrap();
        assert_eq!(r2.action_taken, "concept_link_global");
        let scope2: String = conn.query_row("SELECT scope FROM review_concept_links WHERE from_concept_id='c1' AND to_concept_id='c2'", [], |r| r.get(0)).unwrap();
        assert_eq!(scope2, "global");
        let n2: i64 = conn.query_row("SELECT COUNT(*) FROM review_concept_links WHERE from_concept_id='c1' AND to_concept_id='c2'", [], |r| r.get(0)).unwrap();
        assert_eq!(n2, 1, "升级 global 后只有一条边");

        // global 边对所有标准可见
        assert_eq!(
            list_review_concept_links_impl(&conn, "s1").unwrap().len(),
            1
        );
        assert_eq!(
            list_review_concept_links_impl(&conn, "s2").unwrap().len(),
            1
        );
        assert_eq!(
            list_review_concept_links_impl(&conn, "s_other")
                .unwrap()
                .len(),
            1,
            "global 边跨标准可见"
        );
    }

    /// 复核驳回负例（A2 方向1 v2）：驳回映射记入溯源，list_review_negatives 按 standard_id 返回
    #[test]
    fn test_review_negatives() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c1','主变')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s2','DL/T 2','标准2')", []).unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('3.1','s1','主变试验')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('4.1','s2','主变试验')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name) VALUES ('i1','r1','主变压器变比')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name) VALUES ('i2','r1','绝缘油击穿')",
            [],
        )
        .unwrap();

        // 驳回 s1 的 3.1↔i1、3.1↔i2；驳回 s2 的 4.1↔i1
        save_review_feedback_impl(
            &mut conn,
            "a1",
            "s1",
            "3.1",
            Some("r1"),
            "i1",
            "reject",
            Some("张三"),
            Some("错误"),
        )
        .unwrap();
        save_review_feedback_impl(
            &mut conn,
            "a2",
            "s1",
            "3.1",
            Some("r1"),
            "i2",
            "reject",
            Some("张三"),
            None,
        )
        .unwrap();
        save_review_feedback_impl(
            &mut conn,
            "a3",
            "s2",
            "4.1",
            Some("r1"),
            "i1",
            "reject",
            Some("李四"),
            None,
        )
        .unwrap();

        // s1 下 2 条负例（3.1↔i1, 3.1↔i2）
        let neg_s1 = list_review_negatives_impl(&conn, "s1").unwrap();
        assert_eq!(neg_s1.len(), 2);
        // s2 下 1 条负例（4.1↔i1）
        let neg_s2 = list_review_negatives_impl(&conn, "s2").unwrap();
        assert_eq!(neg_s2.len(), 1);
        assert_eq!(neg_s2[0].clause_id, "4.1");
        assert_eq!(neg_s2[0].item_id, "i1");
        // s_other 下 0 条
        assert_eq!(
            list_review_negatives_impl(&conn, "s_other").unwrap().len(),
            0
        );
    }

    /// get_concept_references：列出某概念被哪些标准/报告标引（含属性值）
    #[test]
    fn test_get_concept_references() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-t','变压器')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute("INSERT INTO standard_ontology (standard_id, concept_id, property_id) VALUES ('s1','c-t','')", []).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO report_ontology (report_id, concept_id, property_id, property_value) VALUES ('r1','c-t','p-v','110kV')", []).unwrap();

        let refs = get_concept_references_impl(&conn, "c-t").unwrap();
        assert_eq!(refs.len(), 2);
        let std_ref = refs.iter().find(|r| r.source_type == "standard").unwrap();
        assert_eq!(std_ref.source_id, "s1");
        assert_eq!(std_ref.source_name, "GB/T 1");
        assert!(std_ref.property_id.is_none());
        let rep_ref = refs.iter().find(|r| r.source_type == "report").unwrap();
        assert_eq!(rep_ref.source_id, "r1");
        assert_eq!(rep_ref.source_name, "R1");
        assert_eq!(rep_ref.property_value.as_deref(), Some("110kV"));

        // 无标引的概念 → 空
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-x','无标引')",
            [],
        )
        .unwrap();
        let empty = get_concept_references_impl(&conn, "c-x").unwrap();
        assert!(empty.is_empty());
    }

    /// merge_ontology_concepts：source 的标引 + 子节点迁移到 target，删除 source（冲突保留 target）
    #[test]
    fn test_merge_ontology_concepts() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-a','主变')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-b','变压器')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, parent_id) VALUES ('c-child','油浸式','c-a')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute("INSERT INTO standard_ontology (standard_id, concept_id, property_id) VALUES ('s1','c-a','')", []).unwrap();
        conn.execute("INSERT INTO standard_ontology (standard_id, concept_id, property_id) VALUES ('s1','c-b','')", []).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO report_ontology (report_id, concept_id, property_id, property_value) VALUES ('r1','c-a','p-v','110kV')", []).unwrap();

        // 合并 c-a → c-b：标准标引冲突（s1-c-a 与 s1-c-b 都是纯概念）→ 删 c-a 的；报告标引迁移
        let migrated = merge_ontology_concepts_impl(&mut conn, "c-a", "c-b").unwrap();
        assert_eq!(migrated, 1); // 报告 1 条迁移，标准 0 条（冲突删除）

        // source 删除
        let n_a: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM ontology_concepts WHERE id='c-a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_a, 0);
        // 子节点重挂到 target
        let parent: String = conn
            .query_row(
                "SELECT parent_id FROM ontology_concepts WHERE id='c-child'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(parent, "c-b");
        // 报告标引迁移到 target
        let rep_concept: String = conn
            .query_row(
                "SELECT concept_id FROM report_ontology WHERE report_id='r1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rep_concept, "c-b");
        // 标准标引：冲突保留 target 的（1 条 c-b）
        let n_std: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM standard_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n_std, 1);
        let std_concept: String = conn
            .query_row(
                "SELECT concept_id FROM standard_ontology WHERE standard_id='s1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(std_concept, "c-b");
        // 相同 source/target → 错误
        let err = merge_ontology_concepts_impl(&mut conn, "c-b", "c-b").unwrap_err();
        assert!(err.contains("不能相同"));
    }

    /// get_referenced_concept_ids：聚合 5 张标引表的 concept_id 并集（去重）
    #[test]
    fn test_get_referenced_concept_ids() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        // 空库 → 空集合
        assert!(get_referenced_concept_ids_impl(&conn).unwrap().is_empty());

        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-a','A')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-b','B')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-orphan','孤儿')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        // c-a 被标准 + 报告标引（重复，应去重）
        conn.execute("INSERT INTO standard_ontology (standard_id, concept_id, property_id) VALUES ('s1','c-a','')", []).unwrap();
        conn.execute("INSERT INTO report_ontology (report_id, concept_id, property_id, property_value) VALUES ('r1','c-a','p-v','110kV')", []).unwrap();
        // c-b 被条款标引（需先插入 clause 满足外键）
        conn.execute(
            "INSERT INTO clauses (clause_id, standard_id, title) VALUES ('7.1','s1','条款7.1')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO clause_ontology (standard_id, clause_id, concept_id, property_id, relation) VALUES ('s1','7.1','c-b','','constrains')", []).unwrap();

        let refs = get_referenced_concept_ids_impl(&conn).unwrap();
        assert_eq!(refs, vec!["c-a".to_string(), "c-b".to_string()]);
        // c-orphan 不在集合中（孤儿）
        assert!(!refs.iter().any(|id| id == "c-orphan"));
    }

    /// concept_relations（P5）：save/list/delete + 概念删除级联
    #[test]
    fn test_concept_relations() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-w','绕组')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-t','变压器')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-o','绝缘油')",
            [],
        )
        .unwrap();

        // 空库 → 空
        assert!(list_concept_relations_impl(&conn).unwrap().is_empty());

        // 写入两条关系（part_of + measures），带 confidence/source（M4 P0 ②）
        let n = save_concept_relations_impl(
            &mut conn,
            vec![
                ConceptRelation {
                    from_concept_id: "c-w".into(),
                    to_concept_id: "c-t".into(),
                    relation: "part_of".into(),
                    confidence: 0.7,
                    source: "llm".into(),
                    source_side: "standard".into(),
                    version: 1,
                    updated_at: None,
                    ..Default::default()
                },
                ConceptRelation {
                    from_concept_id: "c-o".into(),
                    to_concept_id: "c-t".into(),
                    relation: "measures".into(),
                    confidence: 0.9,
                    source: "review".into(),
                    source_side: "report".into(),
                    version: 1,
                    updated_at: None,
                    ..Default::default()
                },
            ],
        )
        .unwrap();
        assert_eq!(n, 2);
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 2);
        assert!(rels.iter().any(|r| r.from_concept_id == "c-w"
            && r.to_concept_id == "c-t"
            && r.relation == "part_of"
            && (r.confidence - 0.7).abs() < 1e-9
            && r.source == "llm"
            && r.source_side == "standard"));
        assert!(rels.iter().any(|r| r.from_concept_id == "c-o"
            && r.to_concept_id == "c-t"
            && r.relation == "measures"
            && (r.confidence - 0.9).abs() < 1e-9
            && r.source == "review"
            && r.source_side == "report"));

        // 自环/空 id 被过滤
        save_concept_relations_impl(
            &mut conn,
            vec![ConceptRelation {
                from_concept_id: "c-t".into(),
                to_concept_id: "c-t".into(),
                relation: "related_to".into(),
                confidence: 1.0,
                source: "manual".into(),
                source_side: "manual".into(),
                version: 1,
                updated_at: None,
                ..Default::default()
            }],
        )
        .unwrap();
        assert_eq!(list_concept_relations_impl(&conn).unwrap().len(), 2);

        // 删除单条
        delete_concept_relation_impl(&conn, "c-o".into(), "c-t".into(), "measures".into()).unwrap();
        assert_eq!(list_concept_relations_impl(&conn).unwrap().len(), 1);

        // 概念删除 → 级联删除关系
        conn.execute("DELETE FROM ontology_concepts WHERE id='c-w'", [])
            .unwrap();
        assert!(list_concept_relations_impl(&conn).unwrap().is_empty());
    }

    /// WP-2 多源佐证：独立来源提升置信度，同源去重，manual 最高优先级封顶 1.0
    #[test]
    fn test_concept_relation_corroboration() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-w','绕组')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-t','变压器')",
            [],
        )
        .unwrap();

        // 1. 单一 llm 来源（std1）→ confidence=0.7, corroborations=1, status=active
        save_concept_relations_impl(
            &mut conn,
            vec![ConceptRelation {
                from_concept_id: "c-w".into(),
                to_concept_id: "c-t".into(),
                relation: "part_of".into(),
                source: "llm".into(),
                source_side: "standard".into(),
                source_ref: "std1".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert!((rels[0].confidence - 0.7).abs() < 1e-9);
        assert_eq!(rels[0].corroborations, 1);
        assert_eq!(rels[0].status, "active");

        // 2. 第二个独立来源（std2）佐证 → corroborations=2, confidence=0.7+0.1=0.8
        save_concept_relations_impl(
            &mut conn,
            vec![ConceptRelation {
                from_concept_id: "c-w".into(),
                to_concept_id: "c-t".into(),
                relation: "part_of".into(),
                source: "llm".into(),
                source_side: "standard".into(),
                source_ref: "std2".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels[0].corroborations, 2);
        assert!((rels[0].confidence - 0.8).abs() < 1e-9);

        // 3. 同一来源重复标引（std2 再来）→ 去重，corroborations 仍为 2
        save_concept_relations_impl(
            &mut conn,
            vec![ConceptRelation {
                from_concept_id: "c-w".into(),
                to_concept_id: "c-t".into(),
                relation: "part_of".into(),
                source: "llm".into(),
                source_side: "standard".into(),
                source_ref: "std2".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels[0].corroborations, 2);
        assert!((rels[0].confidence - 0.8).abs() < 1e-9);

        // 4. manual 来源 → 最高优先级，source 升级为 manual，confidence 封顶 1.0
        save_concept_relations_impl(
            &mut conn,
            vec![ConceptRelation {
                from_concept_id: "c-w".into(),
                to_concept_id: "c-t".into(),
                relation: "part_of".into(),
                source: "manual".into(),
                source_side: "manual".into(),
                source_ref: "user".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels[0].source, "manual");
        assert_eq!(rels[0].confidence, 1.0);
        assert_eq!(rels[0].status, "active");
    }

    /// WP-2 剪枝：新鲜边不剪；时间衰减后有效置信度低于阈值的非 manual 边被剪；幂等
    #[test]
    fn test_prune_low_confidence_edges() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-a','A')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-b','B')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-c','C')",
            [],
        )
        .unwrap();

        // mined 边（0.5）+ llm 边（0.7），均新鲜（last_confirmed_at=now）
        save_concept_relations_impl(
            &mut conn,
            vec![
                ConceptRelation {
                    from_concept_id: "c-a".into(),
                    to_concept_id: "c-b".into(),
                    relation: "related_to".into(),
                    source: "mined".into(),
                    source_side: "standard".into(),
                    source_ref: "std1".into(),
                    ..Default::default()
                },
                ConceptRelation {
                    from_concept_id: "c-a".into(),
                    to_concept_id: "c-c".into(),
                    relation: "related_to".into(),
                    source: "llm".into(),
                    source_side: "standard".into(),
                    source_ref: "std1".into(),
                    ..Default::default()
                },
            ],
        )
        .unwrap();

        // 新鲜边都不剪（0.5 / 0.7 均 > 0.3）
        assert_eq!(prune_low_confidence_edges_impl(&mut conn).unwrap(), 0);

        // 把 mined 边 last_confirmed_at 设为 60 天前 → 有效 0.5*max(0.5,1-0.6)=0.25 < 0.3 → 剪
        conn.execute(
            "UPDATE concept_relations SET last_confirmed_at = datetime('now', '-60 days') WHERE from_concept_id='c-a' AND to_concept_id='c-b'",
            [],
        )
        .unwrap();
        assert_eq!(prune_low_confidence_edges_impl(&mut conn).unwrap(), 1);

        let rels = list_concept_relations_impl(&conn).unwrap();
        let mined = rels.iter().find(|r| r.to_concept_id == "c-b").unwrap();
        assert_eq!(mined.status, "pruned");
        let llm = rels.iter().find(|r| r.to_concept_id == "c-c").unwrap();
        assert_eq!(llm.status, "active"); // llm 0.7 新鲜，不剪

        // 幂等：已剪的跳过，再跑返回 0
        assert_eq!(prune_low_confidence_edges_impl(&mut conn).unwrap(), 0);
    }

    /// 本体版本管理（M4 P1）：version 递增 + updated_at + ontology_provenance 溯源
    #[test]
    fn test_ontology_versioning() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();

        let ver = |conn: &rusqlite::Connection, id: &str| -> i64 {
            conn.query_row(
                "SELECT version FROM ontology_concepts WHERE id = ?1",
                rusqlite::params![id],
                |r| r.get(0),
            )
            .unwrap()
        };

        // 1. 新建概念 → version=1，provenance 'create'（actor=source）
        upsert_ontology_concepts_impl(
            &mut conn,
            vec![OntologyConcept {
                id: "c-t".into(),
                name: "变压器".into(),
                aliases: None,
                parent_id: None,
                kind: Some("equipment".into()),
                source: Some("llm".into()),
                description: None,
                created_at: None,
                version: 1,
                updated_at: None,
            }],
        )
        .unwrap();
        assert_eq!(ver(&conn, "c-t"), 1);
        let prov = list_ontology_provenance_impl(&conn, "concept", "c-t").unwrap();
        assert_eq!(prov.len(), 1);
        assert_eq!(prov[0].action, "create");
        assert_eq!(prov[0].actor.as_deref(), Some("llm"));
        assert!(prov[0].snapshot.is_some());

        // 2. 实质变更（改 name + source）→ version=2，provenance 'update'
        upsert_ontology_concepts_impl(
            &mut conn,
            vec![OntologyConcept {
                id: "c-t".into(),
                name: "主变压器".into(),
                aliases: None,
                parent_id: None,
                kind: Some("equipment".into()),
                source: Some("manual".into()),
                description: None,
                created_at: None,
                version: 1,
                updated_at: None,
            }],
        )
        .unwrap();
        assert_eq!(ver(&conn, "c-t"), 2);
        let prov2 = list_ontology_provenance_impl(&conn, "concept", "c-t").unwrap();
        assert_eq!(prov2.len(), 2);
        let actions2: Vec<&str> = prov2.iter().map(|p| p.action.as_str()).collect();
        assert!(actions2.contains(&"update"));
        assert!(actions2.contains(&"create"));

        // 3. 幂等重导入（无变化）→ version 不变，provenance 不增
        upsert_ontology_concepts_impl(
            &mut conn,
            vec![OntologyConcept {
                id: "c-t".into(),
                name: "主变压器".into(),
                aliases: None,
                parent_id: None,
                kind: Some("equipment".into()),
                source: Some("manual".into()),
                description: None,
                created_at: None,
                version: 1,
                updated_at: None,
            }],
        )
        .unwrap();
        assert_eq!(ver(&conn, "c-t"), 2); // 未变
        assert_eq!(
            list_ontology_provenance_impl(&conn, "concept", "c-t")
                .unwrap()
                .len(),
            2
        ); // 未增

        // 4. 删除 → provenance 'delete'
        delete_ontology_concept_impl(&mut conn, "c-t".into()).unwrap();
        let prov3 = list_ontology_provenance_impl(&conn, "concept", "c-t").unwrap();
        assert_eq!(prov3.len(), 3);
        let actions3: Vec<&str> = prov3.iter().map(|p| p.action.as_str()).collect();
        assert!(actions3.contains(&"delete"));

        // 5. 关系版本：新建 → version=1，provenance 'create'
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-w','绕组')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-t2','变压器2')",
            [],
        )
        .unwrap();
        save_concept_relations_impl(
            &mut conn,
            vec![ConceptRelation {
                from_concept_id: "c-w".into(),
                to_concept_id: "c-t2".into(),
                relation: "part_of".into(),
                confidence: 0.7,
                source: "llm".into(),
                source_side: "standard".into(),
                version: 1,
                updated_at: None,
                ..Default::default()
            }],
        )
        .unwrap();
        let rels = list_concept_relations_impl(&conn).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].version, 1);
        let rprov = list_ontology_provenance_impl(&conn, "relation", "c-w|c-t2|part_of").unwrap();
        assert_eq!(rprov.len(), 1);
        assert_eq!(rprov[0].action, "create");
        assert_eq!(rprov[0].actor.as_deref(), Some("llm"));

        // 6. 合并概念 → source 'delete'（merged into）+ target 'update'（absorbed）
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-a','A')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ontology_concepts (id, name) VALUES ('c-b','B')",
            [],
        )
        .unwrap();
        merge_ontology_concepts_impl(&mut conn, "c-a", "c-b").unwrap();
        let mprov = list_ontology_provenance_impl(&conn, "concept", "c-a").unwrap();
        assert!(mprov
            .iter()
            .any(|p| p.action == "delete" && p.note.as_deref() == Some("merged into c-b")));
        let tprov = list_ontology_provenance_impl(&conn, "concept", "c-b").unwrap();
        assert!(tprov
            .iter()
            .any(|p| p.action == "update" && p.note.as_deref() == Some("absorbed c-a")));
    }
}
