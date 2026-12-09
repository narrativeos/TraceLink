// ============================================================================/
// db/ontology.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::{json, Value};
use tauri::State;
use trace_core::db::ontology::delete_ontology_concept_impl;
use trace_core::db::ontology::upsert_ontology_concepts_impl;
use trace_core::db::ontology::ClauseOntologyRow;
use trace_core::db::ontology::ClauseRelation;
use trace_core::db::ontology::ItemOntologyRow;
use trace_core::db::ontology::OntologyConcept;
use trace_core::db::ontology::OntologyEntry;
use trace_core::db::ontology::OntologyProperty;
use trace_core::db::ontology::StandardChapter;
use trace_core::db::DbState;
#[tauri::command]
pub fn list_ontology_concepts(state: State<DbState>) -> Result<Vec<OntologyConcept>, String> {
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

#[tauri::command]
pub fn upsert_ontology_concepts(
    state: State<DbState>,
    concepts: Vec<OntologyConcept>,
) -> Result<usize, String> {
    let mut conn = state.lock();
    upsert_ontology_concepts_impl(&mut conn, concepts)
}

#[tauri::command]
pub fn delete_ontology_concept(state: State<DbState>, id: String) -> Result<(), String> {
    let mut conn = state.lock();
    delete_ontology_concept_impl(&mut conn, id)
}

#[tauri::command]
pub fn list_ontology_properties(state: State<DbState>) -> Result<Vec<OntologyProperty>, String> {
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

#[tauri::command]
pub fn upsert_ontology_properties(
    state: State<DbState>,
    properties: Vec<OntologyProperty>,
) -> Result<usize, String> {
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

#[tauri::command]
pub fn delete_ontology_property(state: State<DbState>, id: String) -> Result<(), String> {
    let conn = state.lock();
    conn.execute("DELETE FROM ontology_properties WHERE id = ?1", rusqlite::params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn plan_scope_ontology(
    state: State<DbState>,
    scope: serde_json::Value,
) -> Result<serde_json::Value, String> {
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
        trace_core::import::scope::plan_ontology(&existing, &scope);
    Ok(json!({
        "toUpsert": to_upsert,
        "properties": properties,
        "entries": entries,
        "relations": relations,
    }))
}

#[tauri::command]
pub fn save_standard_ontology(
    state: State<DbState>,
    standard_id: String,
    entries: Vec<OntologyEntry>,
) -> Result<usize, String> {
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

#[tauri::command]
pub fn get_standard_ontology(
    state: State<DbState>,
    standard_id: String,
) -> Result<Vec<OntologyEntry>, String> {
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

#[tauri::command]
pub fn save_report_ontology(
    state: State<DbState>,
    report_id: String,
    entries: Vec<OntologyEntry>,
) -> Result<usize, String> {
    let mut conn = state.lock();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM report_ontology WHERE report_id = ?1", rusqlite::params![report_id])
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

#[tauri::command]
pub fn get_report_ontology(
    state: State<DbState>,
    report_id: String,
) -> Result<Vec<OntologyEntry>, String> {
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

#[tauri::command]
#[allow(clippy::type_complexity)]
pub fn get_standard_chapters(
    state: State<DbState>,
    standard_id: String,
) -> Result<Vec<StandardChapter>, String> {
    let conn = state.lock();
    let mut stmt = conn
        .prepare(
            "SELECT chapter_id, title, scope, scope_source, level, seq, clause_count, testable_count, is_testable, test_mode, chapter_role
             FROM standard_chapters
             WHERE standard_id = ?1 ORDER BY seq, chapter_id",
        )
        .map_err(|e| e.to_string())?;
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
                Ok(OntologyEntry { concept_id: r.get(0)?, property_id: None, property_value: None })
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

#[tauri::command]
pub fn get_clause_ontology(
    state: State<DbState>,
    standard_id: String,
) -> Result<Vec<ClauseOntologyRow>, String> {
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

#[tauri::command]
pub fn get_item_ontology(
    state: State<DbState>,
    report_id: String,
) -> Result<Vec<ItemOntologyRow>, String> {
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

#[tauri::command]
pub fn get_clause_relations(
    state: State<DbState>,
    standard_id: String,
) -> Result<Vec<ClauseRelation>, String> {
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

// 子模块声明（与 core 的 db/ontology.rs 层级一致）
pub mod relations;
pub mod review;

// 子模块 re-export（与原始 db/ontology.rs 一致：注册路径 db::ontology::<cmd> 保持有效）
pub use relations::*;
pub use review::*;
