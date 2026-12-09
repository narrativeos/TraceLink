// ============================================================================/
// db/ontology/relations.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::ontology::get_concept_references_impl;
use trace_core::db::ontology::relations::accept_concept_relation_impl;
use trace_core::db::ontology::relations::clear_mined_edges_impl;
use trace_core::db::ontology::relations::delete_concept_relation_impl;
use trace_core::db::ontology::relations::get_referenced_concept_ids_impl;
use trace_core::db::ontology::relations::list_concept_relations_impl;
use trace_core::db::ontology::relations::merge_ontology_concepts_impl;
use trace_core::db::ontology::relations::prune_low_confidence_edges_impl;
use trace_core::db::ontology::relations::reject_concept_relation_impl;
use trace_core::db::ontology::relations::save_concept_relations_impl;
use trace_core::db::ontology::relations::ConceptRelation;
use trace_core::db::ontology::ConceptReference;
use trace_core::db::DbState;
#[tauri::command]
pub fn get_concept_references(
    state: State<DbState>,
    concept_id: String,
) -> Result<Vec<ConceptReference>, String> {
    let conn = state.lock();
    get_concept_references_impl(&conn, &concept_id)
}

#[tauri::command]
pub fn merge_ontology_concepts(
    state: State<DbState>,
    source_id: String,
    target_id: String,
) -> Result<i64, String> {
    let mut conn = state.lock();
    merge_ontology_concepts_impl(&mut conn, &source_id, &target_id)
}

#[tauri::command]
pub fn get_referenced_concept_ids(state: State<DbState>) -> Result<Vec<String>, String> {
    let conn = state.lock();
    get_referenced_concept_ids_impl(&conn)
}

#[tauri::command]
pub fn list_concept_relations(state: State<DbState>) -> Result<Vec<ConceptRelation>, String> {
    let conn = state.lock();
    list_concept_relations_impl(&conn)
}

#[tauri::command]
pub fn save_concept_relations(
    state: State<DbState>,
    relations: Vec<ConceptRelation>,
) -> Result<usize, String> {
    let mut conn = state.lock();
    save_concept_relations_impl(&mut conn, relations)
}

#[tauri::command]
pub fn delete_concept_relation(
    state: State<DbState>,
    from_concept_id: String,
    to_concept_id: String,
    relation: String,
) -> Result<(), String> {
    let conn = state.lock();
    delete_concept_relation_impl(&conn, from_concept_id, to_concept_id, relation)
}

#[tauri::command]
pub fn accept_concept_relation(
    state: State<DbState>,
    from_concept_id: String,
    to_concept_id: String,
    relation: String,
) -> Result<(), String> {
    let mut conn = state.lock();
    accept_concept_relation_impl(&mut conn, &from_concept_id, &to_concept_id, &relation)
}

#[tauri::command]
pub fn reject_concept_relation(
    state: State<DbState>,
    from_concept_id: String,
    to_concept_id: String,
    relation: String,
) -> Result<(), String> {
    let conn = state.lock();
    reject_concept_relation_impl(&conn, &from_concept_id, &to_concept_id, &relation)
}

#[tauri::command]
pub fn clear_mined_edges(state: State<DbState>) -> Result<i64, String> {
    let conn = state.lock();
    clear_mined_edges_impl(&conn)
}

#[tauri::command]
pub fn prune_low_confidence_edges(state: State<DbState>) -> Result<i64, String> {
    let mut conn = state.lock();
    prune_low_confidence_edges_impl(&mut conn)
}
