// ============================================================================
// 路由：156 个 Tauri 命令 → REST 端点（命名一一对应，不发明新语义）
// ----------------------------------------------------------------------------
// POST /api/<cmd>  ↔  命令 <cmd>（请求体 = 命令参数对象，响应 = { data } / { error }）
// GET  /api/events/<channel>  ↔  SSE 事件订阅（channel 的 `://` → `/`）
// GET  /  → 静态资源（web-ui/dist）
// ============================================================================
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde_json::{json, Value};

use crate::state::{AppState, SseSink};

/// 统一响应：成功包 { data }，失败包 { error }。
pub type ApiResult = Result<Json<Value>, ApiError>;

pub struct ApiError(String);

impl ApiError {
    pub fn msg(s: impl Into<String>) -> Self {
        Self(s.into())
    }
}

impl From<String> for ApiError {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": self.0 }))).into_response()
    }
}

/// 路由表：命令名 → 处理函数。新增命令时在此注册（与 generate_handler! 同构）。
// ---- WP-4 生成（契约 commands × trace-core impl）----
async fn accept_concept_relation(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.db.lock();
    trace_core::db::ontology::relations::accept_concept_relation_impl(
        &mut conn,
        body.get("fromConceptId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 fromConceptId"))?,
        body.get("toConceptId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 toConceptId"))?,
        body.get("relation")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 relation"))?,
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn add_mapping(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::sessions::add_mapping_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?,
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?,
        body.get("itemId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 itemId"))?,
        body.get("reviewer").and_then(|v| v.as_str()),
        body.get("note").and_then(|v| v.as_str()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn assign_domain(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    trace_core::db::domains::assign_domain_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
        body.get("domainId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 domainId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn backup_database(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::backup::backup_database_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn cancel_import_job(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let sink = SseSink::new(state.events.clone());
    trace_core::import::jobs::cancel_import_job_impl(
        &state.db,
        state.worker.clone(),
        &sink,
        body.get("jobId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 jobId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn change_mapping(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::sessions::change_mapping_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?,
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?,
        body.get("oldItemId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 oldItemId"))?,
        body.get("newItemId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 newItemId"))?,
        body.get("reviewer").and_then(|v| v.as_str()),
        body.get("note").and_then(|v| v.as_str()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn check_ontology_integrity(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::standards::check_ontology_integrity_impl(
        &state.db,
        body.get("standardIds")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn checkpoint_delete_thread(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::checkpoints::checkpoint_delete_thread_impl(
        &state.db,
        body.get("threadId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 threadId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn checkpoint_get_tuple(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::checkpoints::checkpoint_get_tuple_impl(
        &state.db,
        body.get("threadId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 threadId"))?
            .to_string(),
        body.get("checkpointNs")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 checkpointNs"))?
            .to_string(),
        body.get("checkpointId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn checkpoint_list(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let out = trace_core::db::checkpoints::checkpoint_list_impl(
        &state.db,
        body.get("threadId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 threadId"))?
            .to_string(),
        body.get("checkpointNs")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("limit").and_then(|v| v.as_i64()).map(|v| v as i32),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn checkpoint_put(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let out = trace_core::db::checkpoints::checkpoint_put_impl(
        &state.db,
        body.get("threadId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 threadId"))?
            .to_string(),
        body.get("checkpointNs")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 checkpointNs"))?
            .to_string(),
        body.get("checkpoint")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 checkpoint"))?
            .to_string(),
        body.get("metadata")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("newWrites")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn checkpoint_put_writes(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::checkpoints::checkpoint_put_writes_impl(
        &state.db,
        body.get("threadId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 threadId"))?
            .to_string(),
        body.get("checkpointNs")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 checkpointNs"))?
            .to_string(),
        body.get("checkpointId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 checkpointId"))?
            .to_string(),
        body.get("taskId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 taskId"))?
            .to_string(),
        body.get("writes")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 writes"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn clear_mined_edges(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::ontology::relations::clear_mined_edges_impl(&conn)?;
    Ok(Json(json!({ "data": out })))
}

async fn compile_check_spec_cmd(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::rules::evaluate::compile_check_spec_cmd_impl(
        &state.db,
        body.get("spec").cloned().unwrap_or(Value::Null),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn confirm_import_stage(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::import::jobs::confirm_import_stage_impl(
        &conn,
        body.get("jobId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 jobId"))?,
        body.get("stage")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 stage"))?,
        body.get("actor")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn confirm_match(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::alignment::pipeline::confirm_match_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn create_domain(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    trace_core::db::domains::create_domain_impl(
        &conn,
        body.get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 id"))?,
        body.get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 name"))?,
        body.get("description").and_then(|v| v.as_str()),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn db_scale_metrics(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::scale::db_scale_metrics_impl(&state.db);
    Ok(Json(
        json!({ "data": serde_json::to_value(out).unwrap_or(Value::Null) }),
    ))
}

async fn delete_concept_relation(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    trace_core::db::ontology::relations::delete_concept_relation_impl(
        &conn,
        body.get("fromConceptId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 fromConceptId"))?
            .to_string(),
        body.get("toConceptId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 toConceptId"))?
            .to_string(),
        body.get("relation")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 relation"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn delete_domain(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    trace_core::db::domains::delete_domain_impl(
        &state.db,
        body.get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 id"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn delete_embedding(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::vectors::delete_embedding_impl(
        &state.db,
        body.get("collection")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 collection"))?
            .to_string(),
        body.get("refId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 refId"))?
            .to_string(),
        body.get("model")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 model"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn delete_import_job(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::import::jobs::delete_import_job_impl(
        &state.db,
        body.get("jobId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 jobId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn delete_ontology_concept(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.db.lock();
    trace_core::db::ontology::delete_ontology_concept_impl(
        &mut conn,
        body.get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 id"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn delete_ontology_property(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::ontology::delete_ontology_property_impl(
        &state.db,
        body.get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 id"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn delete_session(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    trace_core::db::sessions::delete_session_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn delete_verification_plans(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::standards::delete_verification_plans_impl(
        &state.db,
        body.get("sessionId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 sessionId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn generate_check_templates(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::standards::generate_check_templates_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_alignment_phase(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::alignment::pipeline::get_alignment_phase_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_check_templates(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::standards::get_check_templates_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_clause_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::get_clause_ontology_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_clause_relations(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::get_clause_relations_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_concept_references(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::ontology::get_concept_references_impl(
        &conn,
        body.get("conceptId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 conceptId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_data_dir(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::files::get_data_dir_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn get_embedding(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let out = trace_core::db::vectors::get_embedding_impl(
        &state.db,
        body.get("collection")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 collection"))?
            .to_string(),
        body.get("refId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 refId"))?
            .to_string(),
        body.get("model")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 model"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_import_job(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let out = trace_core::import::jobs::get_import_job_impl(
        &state.db,
        body.get("jobId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 jobId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_import_provenance(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::import::jobs::get_import_provenance_impl(
        &conn,
        body.get("targetType")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 targetType"))?,
        body.get("targetId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 targetId"))?,
    );
    Ok(Json(json!({ "data": out })))
}

async fn get_import_revisions(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::import::jobs::get_import_revisions_impl(
        &conn,
        body.get("targetType")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 targetType"))?,
        body.get("targetId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 targetId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_item_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::get_item_ontology_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_parse_artifact(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::import::parse::pipeline::get_parse_artifact_impl(
        &state.db,
        body.get("docId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 docId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_parse_settings(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::import::parse::settings::get_parse_settings_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn get_referenced_concept_ids(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::ontology::relations::get_referenced_concept_ids_impl(&conn)?;
    Ok(Json(json!({ "data": out })))
}

async fn get_report_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::get_report_ontology_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_report_pdf_path(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::reports::get_report_pdf_path_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_session_full(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::sessions::get_session_full_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_standard_chapters(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::get_standard_chapters_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_standard_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::get_standard_ontology_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_standard_pdf_path(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::standards::get_standard_pdf_path_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn get_verification_plans(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::standards::get_verification_plans_impl(
        &state.db,
        body.get("sessionId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 sessionId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn latest_session_signature(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::sessions::latest_session_signature_impl(
        &state.db,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_checkpoint_edits(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::check_plan_edits::list_checkpoint_edits_impl(
        &state.db,
        body.get("standardNo")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardNo"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_collection_embeddings(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::vectors::list_collection_embeddings_impl(
        &conn,
        body.get("collection")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 collection"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_concept_relations(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::ontology::relations::list_concept_relations_impl(&conn)?;
    Ok(Json(json!({ "data": out })))
}

async fn list_domains(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::domains::list_domains_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn list_ontology_concepts(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::ontology::list_ontology_concepts_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn list_ontology_properties(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::ontology::list_ontology_properties_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn list_ontology_provenance(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::ontology::review::list_ontology_provenance_impl(
        &conn,
        body.get("targetType")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 targetType"))?,
        body.get("targetRef")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 targetRef"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_parse_artifacts(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::import::parse::pipeline::list_parse_artifacts_impl(
        &state.db,
        body.get("limit").and_then(|v| v.as_i64()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_pending_suggestions(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::domains::list_pending_suggestions_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn list_preflight_results(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::preflight::list_preflight_results_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_review_concept_links(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::ontology::review::list_review_concept_links_impl(
        &conn,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_review_negatives(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::ontology::review::list_review_negatives_impl(
        &conn,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn list_sessions(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::sessions::list_sessions_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn list_standard_domains(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::db::domains::list_standard_domains_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn merge_ontology_concepts(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.db.lock();
    let out = trace_core::db::ontology::relations::merge_ontology_concepts_impl(
        &mut conn,
        body.get("sourceId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 sourceId"))?,
        body.get("targetId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 targetId"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn plan_scope_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::plan_scope_ontology_impl(
        &state.db,
        body.get("scope").cloned().unwrap_or(Value::Null),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn precheck_traceview_import(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::import::jobs::precheck_traceview_import_impl(
        &state.db,
        body.get("paths")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn precheck_traceview_report_import(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::import::jobs::precheck_traceview_report_import_impl(
        &state.db,
        body.get("paths")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn probe_parse_services(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::import::parse::settings::probe_parse_services_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn reject_concept_relation(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    trace_core::db::ontology::relations::reject_concept_relation_impl(
        &conn,
        body.get("fromConceptId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 fromConceptId"))?,
        body.get("toConceptId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 toConceptId"))?,
        body.get("relation")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 relation"))?,
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn remove_mapping(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::sessions::remove_mapping_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?,
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?,
        body.get("itemId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 itemId"))?,
        body.get("reviewer").and_then(|v| v.as_str()),
        body.get("note").and_then(|v| v.as_str()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn request_timestamp_anchor(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::timestamp::request_timestamp_anchor_impl(
        &conn,
        body.get("tsaUrl")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 tsaUrl"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn rerun_report_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::reports::rerun_report_ontology_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn rerun_standard_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::standards::rerun_standard_ontology_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn resolve_domain_suggestion(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::domains::resolve_domain_suggestion_impl(
        &state.db,
        body.get("suggestionId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 suggestionId"))?
            .to_string(),
        body.get("accepted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        body.get("domainId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn restore_session(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    trace_core::db::sessions::restore_session_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn resume_import_job(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let sink = SseSink::new(state.events.clone());
    trace_core::import::jobs::resume_import_job_impl(
        &state.db,
        state.worker.clone(),
        &sink,
        body.get("jobId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 jobId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn revise_report_item(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::import::jobs::revise_report_item_impl(
        &conn,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?,
        body.get("itemId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 itemId"))?,
        body.get("field")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 field"))?,
        body.get("newValue")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 newValue"))?,
        body.get("note")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("actor")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn run_preflight_cmd(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::preflight::run_preflight_cmd_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
        body.get("signatureOk").and_then(|v| v.as_bool()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_check_results(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::sessions::save_check_results_impl(
        &state.db,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?
            .to_string(),
        body.get("checks")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_check_templates(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::standards::save_check_templates_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?
            .to_string(),
        body.get("templates")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default(),
        body.get("source")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 source"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_checkpoint_edit(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::check_plan_edits::save_checkpoint_edit_impl(
        &state.db,
        body.get("standardNo")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardNo"))?
            .to_string(),
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?
            .to_string(),
        body.get("checkId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 checkId"))?
            .to_string(),
        body.get("limitText")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("spec").cloned(),
        body.get("checkType")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("certifiedBy")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_clauses(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    trace_core::db::standards::save_clauses_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
        body.get("clauses")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_concept_relations(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.db.lock();
    let out = trace_core::db::ontology::relations::save_concept_relations_impl(
        &mut conn,
        body.get("relations")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_domain_suggestion(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::domains::save_domain_suggestion_impl(
        &state.db,
        body.get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 id"))?
            .to_string(),
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
        body.get("suggestedDomain")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 suggestedDomain"))?
            .to_string(),
        body.get("confidence").and_then(|v| v.as_f64()),
        body.get("reasoning")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_evidence_chains(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::sessions::save_evidence_chains_impl(
        &state.db,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?
            .to_string(),
        body.get("chains")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_mappings(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    trace_core::db::sessions::save_mappings_impl(
        &state.db,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?
            .to_string(),
        body.get("mappings")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_matrix(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    trace_core::db::sessions::save_matrix_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
        &{
            let v: Vec<serde_json::Value> = body
                .get("rows")
                .and_then(|v| v.as_array())
                .map(|a| a.to_vec())
                .unwrap_or_default();
            v
        },
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_parse_settings(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::import::parse::settings::save_parse_settings_impl(
        &state.db,
        body.get("settings").cloned().unwrap_or(Value::Null),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_report_items(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::reports::save_report_items_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
        body.get("items")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_report_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::save_report_ontology_impl(
        &state.db,
        body.get("reportId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 reportId"))?
            .to_string(),
        body.get("entries")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_review_feedback(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.db.lock();
    let out = trace_core::db::ontology::review::save_review_feedback_impl(
        &mut conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?,
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?,
        body.get("reportId").and_then(|v| v.as_str()),
        body.get("itemId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 itemId"))?,
        body.get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 action"))?,
        body.get("reviewer").and_then(|v| v.as_str()),
        body.get("note").and_then(|v| v.as_str()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_source_file(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::files::save_source_file_impl(
        &state.db,
        body.get("filename")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 filename"))?
            .to_string(),
        body.get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 content"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_standard_ontology(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::save_standard_ontology_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
        body.get("entries")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn save_unmatched(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.db.lock();
    trace_core::db::sessions::save_unmatched_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
        body.get("unmatched").cloned().unwrap_or(Value::Null),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_verification_plan(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::standards::save_verification_plan_impl(
        &state.db,
        body.get("plan").cloned().unwrap_or(Value::Null),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn save_verification_plans(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::standards::save_verification_plans_impl(
        &state.db,
        body.get("plans")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn scan_traceview_projects(State(state): State<Arc<AppState>>) -> ApiResult {
    let out = trace_core::import::jobs::scan_traceview_projects_impl(&state.db)?;
    Ok(Json(json!({ "data": out })))
}

async fn set_menu_command_enabled(State(_state): State<Arc<AppState>>) -> ApiResult {
    // TODO: core impl 未就绪（占位）
    Ok(Json(json!({ "data": null })))
}

async fn sign_session_cmd(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::sessions::sign_session_cmd_impl(
        &state.db,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?
            .to_string(),
        body.get("signer")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn start_parse_job(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let out = trace_core::import::parse::pipeline::start_parse_job_impl(
        &state.db,
        state.worker.clone(),
        body.get("pdfPath")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 pdfPath"))?
            .to_string(),
        body.get("docName")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("force").and_then(|v| v.as_bool()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn sync_trace_standard(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    // 参数名跟命令壳/前端绑定走（repo），不走 impl 签名（root 是预解析后的 Path）：
    // 该 impl 非本会话抽取（参数形态与壳不同），路由生成器的「impl 参数名=body 键」
    // 假设在这里失效——壳收 repo 可选路径，handler 自行 resolve。
    let mut conn = state.db.lock();
    let repo = body
        .get("repo")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let root = trace_core::import::trace_standard::resolve_repo_root(repo)?;
    let out = trace_core::import::trace_standard::sync_trace_standard_impl(&mut conn, &root)?;
    Ok(Json(json!({ "data": out })))
}

async fn trace_standard_status(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::import::trace_standard::trace_standard_status_impl(
        &state.db,
        body.get("repo")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn unbind_domain(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    trace_core::db::domains::unbind_domain_impl(
        &state.db,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?
            .to_string(),
        body.get("domainId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 domainId"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn update_mapping_review(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::sessions::update_mapping_review_impl(
        &conn,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?,
        body.get("standardId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 standardId"))?,
        body.get("clauseId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 clauseId"))?,
        body.get("itemId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 itemId"))?,
        body.get("status")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 status"))?,
        body.get("reviewer").and_then(|v| v.as_str()),
        body.get("note").and_then(|v| v.as_str()),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn update_session_status(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::sessions::update_session_status_impl(
        &state.db,
        body.get("alignmentId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 alignmentId"))?
            .to_string(),
        body.get("status")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 status"))?
            .to_string(),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn update_verification_plan(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::standards::update_verification_plan_impl(
        &state.db,
        body.get("planId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 planId"))?
            .to_string(),
        body.get("status")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("result")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("evidence")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn upsert_embedding(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    trace_core::db::vectors::upsert_embedding_impl(
        &state.db,
        body.get("collection")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 collection"))?
            .to_string(),
        body.get("refId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 refId"))?
            .to_string(),
        body.get("model")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 model"))?
            .to_string(),
        body.get("dim").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
        body.get("vector")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_f64().map(|v| v as f32))
                    .collect()
            })
            .unwrap_or_default(),
        body.get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        body.get("refContext")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    )?;
    Ok(Json(json!({ "data": () })))
}

async fn upsert_ontology_concepts(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.db.lock();
    let out = trace_core::db::ontology::upsert_ontology_concepts_impl(
        &mut conn,
        body.get("concepts")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn upsert_ontology_properties(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let out = trace_core::db::ontology::upsert_ontology_properties_impl(
        &state.db,
        body.get("properties")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect()
            })
            .unwrap_or_default(),
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn vector_search(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let out = trace_core::db::vectors::vector_search_impl(
        &state.db,
        body.get("collection")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 collection"))?
            .to_string(),
        body.get("queryVector")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_f64().map(|v| v as f32))
                    .collect()
            })
            .unwrap_or_default(),
        body.get("topK").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn verify_backup(State(_state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let out = trace_core::db::backup::verify_backup_impl(
        body.get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ApiError::msg("缺 path"))?,
    )?;
    Ok(Json(json!({ "data": out })))
}

async fn verify_integrity(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let out = trace_core::db::snapshot::verify_integrity_impl(&conn)?;
    Ok(Json(json!({ "data": out })))
}

pub fn router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        // ---- 标准 ----
        .route("/api/save_standard", post(save_standard))
        .route("/api/list_standards", post(list_standards))
        .route("/api/get_standard", post(get_standard))
        .route("/api/delete_standard", post(delete_standard))
        // ---- 报告 ----
        .route("/api/save_report", post(save_report))
        .route("/api/list_reports", post(list_reports))
        .route("/api/get_report", post(get_report))
        .route("/api/delete_report", post(delete_report))
        // ---- 会话 / 对齐 ----
        .route("/api/save_session", post(save_session))
        .route("/api/run_alignment", post(run_alignment))
        // ---- 导入 ----
        .route(
            "/api/start_standard_import_job",
            post(start_standard_import_job),
        )
        .route(
            "/api/start_report_import_job",
            post(start_report_import_job),
        )
        .route("/api/list_import_jobs", post(list_import_jobs))
        // ---- 设置 ----
        .route("/api/get_setting", post(get_setting))
        .route("/api/set_setting", post(set_setting))
        // ---- 数据健康 / 备份 ----
        .route("/api/get_data_health", post(get_data_health))
        .route("/api/list_backups", post(list_backups))
        // ---- 事件订阅（SSE）----
        .route("/api/events/{*channel}", get(event_stream))
        // ---- WP-4 生成 ----
        .route(
            "/api/accept_concept_relation",
            post(accept_concept_relation),
        )
        .route("/api/add_mapping", post(add_mapping))
        .route("/api/assign_domain", post(assign_domain))
        .route("/api/backup_database", post(backup_database))
        .route("/api/cancel_import_job", post(cancel_import_job))
        .route("/api/change_mapping", post(change_mapping))
        .route(
            "/api/check_ontology_integrity",
            post(check_ontology_integrity),
        )
        .route(
            "/api/checkpoint_delete_thread",
            post(checkpoint_delete_thread),
        )
        .route("/api/checkpoint_get_tuple", post(checkpoint_get_tuple))
        .route("/api/checkpoint_list", post(checkpoint_list))
        .route("/api/checkpoint_put", post(checkpoint_put))
        .route("/api/checkpoint_put_writes", post(checkpoint_put_writes))
        .route("/api/clear_mined_edges", post(clear_mined_edges))
        .route("/api/compile_check_spec_cmd", post(compile_check_spec_cmd))
        .route("/api/confirm_import_stage", post(confirm_import_stage))
        .route("/api/confirm_match", post(confirm_match))
        .route("/api/create_domain", post(create_domain))
        .route("/api/db_scale_metrics", post(db_scale_metrics))
        .route(
            "/api/delete_concept_relation",
            post(delete_concept_relation),
        )
        .route("/api/delete_domain", post(delete_domain))
        .route("/api/delete_embedding", post(delete_embedding))
        .route("/api/delete_import_job", post(delete_import_job))
        .route(
            "/api/delete_ontology_concept",
            post(delete_ontology_concept),
        )
        .route(
            "/api/delete_ontology_property",
            post(delete_ontology_property),
        )
        .route("/api/delete_session", post(delete_session))
        .route(
            "/api/delete_verification_plans",
            post(delete_verification_plans),
        )
        .route(
            "/api/generate_check_templates",
            post(generate_check_templates),
        )
        .route("/api/get_alignment_phase", post(get_alignment_phase))
        .route("/api/get_check_templates", post(get_check_templates))
        .route("/api/get_clause_ontology", post(get_clause_ontology))
        .route("/api/get_clause_relations", post(get_clause_relations))
        .route("/api/get_concept_references", post(get_concept_references))
        .route("/api/get_data_dir", post(get_data_dir))
        .route("/api/get_embedding", post(get_embedding))
        .route("/api/get_import_job", post(get_import_job))
        .route("/api/get_import_provenance", post(get_import_provenance))
        .route("/api/get_import_revisions", post(get_import_revisions))
        .route("/api/get_item_ontology", post(get_item_ontology))
        .route("/api/get_parse_artifact", post(get_parse_artifact))
        .route("/api/get_parse_settings", post(get_parse_settings))
        .route(
            "/api/get_referenced_concept_ids",
            post(get_referenced_concept_ids),
        )
        .route("/api/get_report_ontology", post(get_report_ontology))
        .route("/api/get_report_pdf_path", post(get_report_pdf_path))
        .route("/api/get_session_full", post(get_session_full))
        .route("/api/get_standard_chapters", post(get_standard_chapters))
        .route("/api/get_standard_ontology", post(get_standard_ontology))
        .route("/api/get_standard_pdf_path", post(get_standard_pdf_path))
        .route("/api/get_verification_plans", post(get_verification_plans))
        .route(
            "/api/latest_session_signature",
            post(latest_session_signature),
        )
        .route("/api/list_checkpoint_edits", post(list_checkpoint_edits))
        .route(
            "/api/list_collection_embeddings",
            post(list_collection_embeddings),
        )
        .route("/api/list_concept_relations", post(list_concept_relations))
        .route("/api/list_domains", post(list_domains))
        .route("/api/list_ontology_concepts", post(list_ontology_concepts))
        .route(
            "/api/list_ontology_properties",
            post(list_ontology_properties),
        )
        .route(
            "/api/list_ontology_provenance",
            post(list_ontology_provenance),
        )
        .route("/api/list_parse_artifacts", post(list_parse_artifacts))
        .route(
            "/api/list_pending_suggestions",
            post(list_pending_suggestions),
        )
        .route("/api/list_preflight_results", post(list_preflight_results))
        .route(
            "/api/list_review_concept_links",
            post(list_review_concept_links),
        )
        .route("/api/list_review_negatives", post(list_review_negatives))
        .route("/api/list_sessions", post(list_sessions))
        .route("/api/list_standard_domains", post(list_standard_domains))
        .route(
            "/api/merge_ontology_concepts",
            post(merge_ontology_concepts),
        )
        .route("/api/plan_scope_ontology", post(plan_scope_ontology))
        .route(
            "/api/precheck_traceview_import",
            post(precheck_traceview_import),
        )
        .route(
            "/api/precheck_traceview_report_import",
            post(precheck_traceview_report_import),
        )
        .route("/api/probe_parse_services", post(probe_parse_services))
        .route(
            "/api/reject_concept_relation",
            post(reject_concept_relation),
        )
        .route("/api/remove_mapping", post(remove_mapping))
        .route(
            "/api/request_timestamp_anchor",
            post(request_timestamp_anchor),
        )
        .route("/api/rerun_report_ontology", post(rerun_report_ontology))
        .route(
            "/api/rerun_standard_ontology",
            post(rerun_standard_ontology),
        )
        .route(
            "/api/resolve_domain_suggestion",
            post(resolve_domain_suggestion),
        )
        .route("/api/restore_session", post(restore_session))
        .route("/api/resume_import_job", post(resume_import_job))
        .route("/api/revise_report_item", post(revise_report_item))
        .route("/api/run_preflight_cmd", post(run_preflight_cmd))
        .route("/api/save_check_results", post(save_check_results))
        .route("/api/save_check_templates", post(save_check_templates))
        .route("/api/save_checkpoint_edit", post(save_checkpoint_edit))
        .route("/api/save_clauses", post(save_clauses))
        .route("/api/save_concept_relations", post(save_concept_relations))
        .route("/api/save_domain_suggestion", post(save_domain_suggestion))
        .route("/api/save_evidence_chains", post(save_evidence_chains))
        .route("/api/save_mappings", post(save_mappings))
        .route("/api/save_matrix", post(save_matrix))
        .route("/api/save_parse_settings", post(save_parse_settings))
        .route("/api/save_report_items", post(save_report_items))
        .route("/api/save_report_ontology", post(save_report_ontology))
        .route("/api/save_review_feedback", post(save_review_feedback))
        .route("/api/save_source_file", post(save_source_file))
        .route("/api/save_standard_ontology", post(save_standard_ontology))
        .route("/api/save_unmatched", post(save_unmatched))
        .route("/api/save_verification_plan", post(save_verification_plan))
        .route(
            "/api/save_verification_plans",
            post(save_verification_plans),
        )
        .route(
            "/api/scan_traceview_projects",
            post(scan_traceview_projects),
        )
        .route(
            "/api/set_menu_command_enabled",
            post(set_menu_command_enabled),
        )
        .route("/api/sign_session_cmd", post(sign_session_cmd))
        .route("/api/start_parse_job", post(start_parse_job))
        .route("/api/sync_trace_standard", post(sync_trace_standard))
        .route("/api/trace_standard_status", post(trace_standard_status))
        .route("/api/unbind_domain", post(unbind_domain))
        .route("/api/update_mapping_review", post(update_mapping_review))
        .route("/api/update_session_status", post(update_session_status))
        .route(
            "/api/update_verification_plan",
            post(update_verification_plan),
        )
        .route("/api/upsert_embedding", post(upsert_embedding))
        .route(
            "/api/upsert_ontology_concepts",
            post(upsert_ontology_concepts),
        )
        .route(
            "/api/upsert_ontology_properties",
            post(upsert_ontology_properties),
        )
        .route("/api/vector_search", post(vector_search))
        .route("/api/verify_backup", post(verify_backup))
        .route("/api/verify_integrity", post(verify_integrity))
        .with_state(state.clone());

    // 静态资源：web-ui/dist（存在才挂载）。
    // 用 parent() 而非 join("../web-ui/dist")：后者在运行时靠内核逐级解析 ..，
    // 要求 /app/api-server 目录存在——最终镜像里没有它（只 COPY 了二进制），
    // stat 直接 ENOENT ⇒ exists() 假 ⇒ 静态挂载静默丢失。parent() 是纯词法运算。
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dist = manifest
        .parent()
        .map(|p| p.join("web-ui/dist"))
        .unwrap_or_else(|| manifest.join("web-ui/dist"));
    tracing::info!("静态资源目录 {:?}：{}", dist, dist.exists());
    let app = if dist.exists() {
        Router::new()
            .merge(api)
            .fallback_service(tower_http::services::ServeDir::new(dist))
            .with_state(state)
    } else {
        api.with_state(state)
    };

    // 鉴权门：TRACELINK_API_TOKEN 未设 → 零变化直通；设了 → POST /api/* 过门
    let token = std::env::var("TRACELINK_API_TOKEN").ok();
    app.layer(axum::middleware::from_fn_with_state(
        token,
        crate::middleware::auth::auth_gate,
    ))
    .layer(tower_http::cors::CorsLayer::permissive())
}

// ============================================================================
// 命令处理函数（薄壳：解参数 → 调 core → 包响应）
// ============================================================================

// ---- 标准 ----
#[axum::debug_handler]
async fn save_standard(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let standard: trace_core::db::standards::StandardDTO = serde_json::from_value(
        body.get("standard")
            .cloned()
            .ok_or_else(|| ApiError::msg("缺 standard"))?,
    )
    .map_err(|e| ApiError::msg(e.to_string()))?;
    let conn = state.db.lock();
    let id = trace_core::db::standards::save_standard_impl(&conn, &standard)?;
    Ok(Json(json!({ "data": id })))
}

async fn list_standards(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let list = trace_core::db::standards::list_standards_impl(&conn)?;
    Ok(Json(json!({ "data": list })))
}

async fn get_standard(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let id = body
        .get("standardId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 standardId"))?;
    let conn = state.db.lock();
    let std = trace_core::db::standards::get_standard_impl(&conn, id)?;
    Ok(Json(json!({ "data": std })))
}

async fn delete_standard(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let id = body
        .get("standardId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 standardId"))?;
    let mut conn = state.db.lock();
    trace_core::db::standards::delete_standard_impl(&mut conn, id)?;
    Ok(Json(json!({ "data": true })))
}

// ---- 报告 ----
async fn save_report(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let report = body
        .get("report")
        .cloned()
        .ok_or_else(|| ApiError::msg("缺 report"))?;
    let conn = state.db.lock();
    let id = trace_core::db::reports::save_report_impl(&conn, &report)?;
    Ok(Json(json!({ "data": id })))
}

async fn list_reports(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let list = trace_core::db::reports::list_reports_impl(&conn)?;
    Ok(Json(json!({ "data": list })))
}

async fn get_report(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let id = body
        .get("reportId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 reportId"))?;
    let conn = state.db.lock();
    let r = trace_core::db::reports::get_report_impl(&conn, id)?;
    Ok(Json(json!({ "data": r })))
}

async fn delete_report(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let id = body
        .get("reportId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 reportId"))?;
    let mut conn = state.db.lock();
    trace_core::db::reports::delete_report_impl(&mut conn, id)?;
    Ok(Json(json!({ "data": true })))
}

// ---- 会话 / 对齐 ----
async fn save_session(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let mut conn = state.db.lock();
    let alignment_id = body
        .get("alignmentId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 alignmentId"))?;
    let report_id = body
        .get("reportId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 reportId"))?;
    let engine_version = body.get("engineVersion").and_then(Value::as_str);
    let status = body.get("status").and_then(Value::as_str);
    let operator = body.get("operator").and_then(Value::as_str);
    let summary = body.get("summary");
    let standard_ids: Vec<String> = body
        .get("standardIds")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let result = trace_core::db::sessions::save_session_impl(
        &mut conn,
        alignment_id,
        report_id,
        engine_version,
        status,
        operator,
        summary,
        &standard_ids,
    )?;
    Ok(Json(json!({ "data": result })))
}

async fn run_alignment(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let alignment_id = body
        .get("alignmentId")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 alignmentId"))?;
    let mode = body
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or(trace_core::alignment::pipeline::MODE_FULL);
    // cancel：AtomicBool（SSE 版无需 Tauri 的 runs registry——简化为本地标志）
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // emitter：SSE 版直接广播（与桌面端的 ThrottledEmitter 同通道名）
    let events_tx = state.events.clone();
    let emitter = trace_core::alignment::progress::ThrottledEmitter::new(
        alignment_id.to_string(),
        std::sync::Arc::new(move |payload: Value| {
            // SSE 广播：经 events 通道
            let _ = events_tx.send(payload);
        }),
    );
    let (result, _paused) = trace_core::alignment::pipeline::run_pipeline_inner(
        &state.db,
        alignment_id,
        &cancel,
        &emitter,
        mode,
    )
    .map_err(|e| ApiError::msg(e.to_string()))?;
    Ok(Json(json!({ "data": result })))
}

// ---- 导入 ----
async fn start_standard_import_job(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let items: Vec<trace_core::import::jobs::ImportItem> = serde_json::from_value(
        body.get("items")
            .cloned()
            .ok_or_else(|| ApiError::msg("缺 items"))?,
    )
    .map_err(|e| ApiError::msg(e.to_string()))?;
    let ids =
        trace_core::import::jobs::start_standard_import_job_impl(state.worker.clone(), items)?;
    Ok(Json(json!({ "data": ids })))
}

async fn start_report_import_job(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let items: Vec<trace_core::import::jobs::ImportItem> = serde_json::from_value(
        body.get("items")
            .cloned()
            .ok_or_else(|| ApiError::msg("缺 items"))?,
    )
    .map_err(|e| ApiError::msg(e.to_string()))?;
    let ids = trace_core::import::jobs::start_report_import_job_impl(state.worker.clone(), items)?;
    Ok(Json(json!({ "data": ids })))
}

async fn list_import_jobs(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let jobs = trace_core::import::jobs::list_import_jobs_impl(&conn)?;
    Ok(Json(json!({ "data": jobs })))
}

// ---- 设置 ----
async fn get_setting(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let key = body
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 key"))?;
    let conn = state.db.lock();
    let v = trace_core::db::settings::get_setting_impl(&conn, key)?;
    Ok(Json(json!({ "data": v })))
}

async fn set_setting(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let key = body
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::msg("缺 key"))?;
    let value = body
        .get("value")
        .cloned()
        .ok_or_else(|| ApiError::msg("缺 value"))?;
    let mut conn = state.db.lock();
    trace_core::db::settings::set_setting_impl(&mut conn, key, &value)?;
    Ok(Json(json!({ "data": true })))
}

// ---- 数据健康 / 备份 ----
async fn get_data_health(State(state): State<Arc<AppState>>) -> ApiResult {
    let conn = state.db.lock();
    let h = trace_core::db::sessions::data_health_impl(&conn)?;
    Ok(Json(json!({ "data": h })))
}

async fn list_backups(State(state): State<Arc<AppState>>) -> ApiResult {
    let list = trace_core::db::backup::list_backups_impl(&state.db)?;
    Ok(Json(json!({ "data": list })))
}

// ============================================================================
// SSE 事件流
// ============================================================================

/// GET /api/events/<channel>：SSE 订阅。channel 的 `://` → `/`（如 alignment/progress）。
async fn event_stream(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(channel): axum::extract::Path<String>,
) -> Sse<impl Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>> {
    // 频道路径 → 事件名：`/` → `://`
    let event_name = channel.replace('/', "://");
    let rx = state.events.subscribe();
    let event_name = event_name.to_string();
    let stream = futures_util::stream::unfold(rx, move |mut rx| {
        let event_name = event_name.clone();
        async move {
            loop {
                match rx.recv().await {
                    Ok(v) => {
                        // 只转发本频道的事件（channel 字段匹配）
                        let ch = v.get("channel").and_then(Value::as_str).unwrap_or("");
                        if ch == event_name {
                            // 去掉 channel 字段（SSE 客户端按路径分发，不需要重复）
                            let mut payload = v;
                            if let Some(obj) = payload.as_object_mut() {
                                obj.remove("channel");
                            }
                            let data = serde_json::to_string(&payload).unwrap_or_default();
                            return Some((
                                Ok(axum::response::sse::Event::default().data(data)),
                                rx,
                            ));
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        }
    });
    Sse::new(stream)
}
