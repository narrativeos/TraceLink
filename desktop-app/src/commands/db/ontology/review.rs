// ============================================================================/
// db/ontology/review.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::ontology::review::list_ontology_provenance_impl;
use trace_core::db::ontology::review::list_review_concept_links_impl;
use trace_core::db::ontology::review::list_review_negatives_impl;
use trace_core::db::ontology::review::save_review_feedback_impl;
use trace_core::db::ontology::review::ReviewConceptLink;
use trace_core::db::ontology::review::ReviewFeedbackResult;
use trace_core::db::ontology::review::ReviewNegative;
use trace_core::db::ontology::OntologyProvenance;
use trace_core::db::DbState;
#[tauri::command]
pub fn list_ontology_provenance(
    state: State<DbState>,
    target_type: String,
    target_ref: String,
) -> Result<Vec<OntologyProvenance>, String> {
    let conn = state.lock();
    list_ontology_provenance_impl(&conn, &target_type, &target_ref)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn save_review_feedback(
    db: State<DbState>,
    alignment_id: String,
    standard_id: String,
    clause_id: String,
    report_id: Option<String>,
    item_id: String,
    action: String,
    reviewer: Option<String>,
    note: Option<String>,
) -> Result<ReviewFeedbackResult, String> {
    let mut conn = db.lock();
    save_review_feedback_impl(
        &mut conn,
        &alignment_id,
        &standard_id,
        &clause_id,
        report_id.as_deref(),
        &item_id,
        &action,
        reviewer.as_deref(),
        note.as_deref(),
    )
}

#[tauri::command]
pub fn list_review_concept_links(
    db: State<DbState>,
    standard_id: String,
) -> Result<Vec<ReviewConceptLink>, String> {
    let conn = db.lock();
    list_review_concept_links_impl(&conn, &standard_id)
}

#[tauri::command]
pub fn list_review_negatives(
    db: State<DbState>,
    standard_id: String,
) -> Result<Vec<ReviewNegative>, String> {
    let conn = db.lock();
    list_review_negatives_impl(&conn, &standard_id)
}
