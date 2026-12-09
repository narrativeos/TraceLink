// ============================================================================
// 对齐流水线编排（P5-C1 骨架）
// ----------------------------------------------------------------------------
// 移植自前端 pipeline.js runAlignment + alignmentLifecycle.js：
//   ③ 匹配（matchingGraph）→ ④ 检测项目执行（verificationGraph）
// C1 骨架：输入加载 + I3 检查点 + 会话终态 + 进度通道 + 取消；
// 阶段执行体在 C2-C4 逐步移植（当前返回「尚未移植」错误，前端尚未切换调用）。
//
// 生命周期（与前端 alignmentLifecycle 一致）：
//   running →（成功）completed /（取消）cancelled /（失败）failed + 诊断设置
//   收尾：flush 进度尾部 → 关闭进度通道 → 移除运行注册
// ============================================================================
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::db::DbState;

use super::checkpoint;
use super::inputs;
use super::orchestration::{build_session_result, run_stage_matching, run_stage_verification};
use super::progress::ThrottledEmitter;
use super::state::PipelineState;

/// 会话状态常量（I6：与前端 sessionStatus.js / sessions 表 CHECK 约束一致）
pub const STATUS_RUNNING: &str = "running";
pub const STATUS_COMPLETED: &str = "completed";
pub const STATUS_FAILED: &str = "failed";
pub const STATUS_CANCELLED: &str = "cancelled";
/// 匹配完成、等待人工确认（UI 重设计 §5.3 阶段 D；v58 迁移加入 CHECK 约束）
pub const STATUS_AWAITING_CONFIRM: &str = "awaiting_confirm";

/// 流水线模式（run_alignment 的 mode 参数）
pub const MODE_FULL: &str = "full";
pub const MODE_MATCHING_ONLY: &str = "matching_only";

/// 诊断设置键（与前端 SETTING_KEYS.lastAlignmentError 一致）
pub const SETTING_LAST_ALIGNMENT_ERROR: &str = "tracelink.last_alignment_error";

/// 流水线错误（区分取消与失败：取消不算 failed）
#[derive(Debug)]
pub enum PipelineError {
    /// 用户取消（等价前端 CancelledError）
    Cancelled,
    /// 其他错误
    Other(String),
}

impl PipelineError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, PipelineError::Cancelled)
    }
}

impl From<String> for PipelineError {
    fn from(e: String) -> Self {
        PipelineError::Other(e)
    }
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PipelineError::Cancelled => write!(f, "已取消"),
            PipelineError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

/// 运行中取消检查（阶段/标准/章节边界调用，等价前端 cancelToken.throwIfCancelled）
pub fn check_cancel(cancel: &Arc<AtomicBool>) -> Result<(), PipelineError> {
    if cancel.load(Ordering::SeqCst) {
        Err(PipelineError::Cancelled)
    } else {
        Ok(())
    }
}

/// 运行注册表：alignment_id → 取消标志（每次对齐一个条目，收尾时移除）
#[derive(Default)]
pub struct AlignmentRunRegistry {
    inner: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl AlignmentRunRegistry {
    pub fn register(&self, alignment_id: &str) -> Arc<AtomicBool> {
        let mut map = self.inner.lock().unwrap();
        map.entry(alignment_id.to_string())
            .or_insert_with(|| Arc::new(AtomicBool::new(false)))
            .clone()
    }

    /// 请求取消（等价前端 cancelToken.cancel()；流水线在下一个边界生效）
    pub fn cancel(&self, alignment_id: &str) {
        if let Some(flag) = self.inner.lock().unwrap().get(alignment_id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub fn remove(&self, alignment_id: &str) {
        self.inner.lock().unwrap().remove(alignment_id);
    }
}

/// 取消进行中的对齐（前端「取消」按钮 → 本命令；流水线在阶段边界生效）
/// 匹配上下文（匹配阶段一次性加载的层级数据；单项失败降级为空，等价 JS try/catch 降级）
pub struct MatchingContext {
    pub ontology_snapshot: Value,
    pub concept_vector_index: HashMap<String, Vec<f64>>,
    pub domain_maps: Value,
}

/// 加载匹配上下文 + 就地补全 state 的层级数据：
///   - 本体快照（concepts/properties）→ 标准级/章节级门控
///   - 概念向量索引（ref_id=concept_id）→ 章节门控语义 soft-pass
///   - 领域映射（byStd/byId）→ 领域门控
///   - 每标准 chapters/clauseOnto/clauseRefs → 章节收窄 + 引用链
///   - 报告 ontologyEntries/itemOnto → 本体门控 + 概念中介候选
///
/// 全部 best-effort：任一项失败 → 该项降级为空（非层级匹配），不中断流水线。
pub fn load_matching_context(
    conn: &rusqlite::Connection,
    state: &mut PipelineState,
) -> MatchingContext {
    let ontology_snapshot = crate::db::ontology::list_ontology_snapshot_conn(conn)
        .unwrap_or_else(|_| json!({ "concepts": [], "properties": [] }));

    let mut concept_vector_index: HashMap<String, Vec<f64>> = HashMap::new();
    if let Ok(rows) = crate::db::vectors::list_collection_embeddings_impl(conn, "concept") {
        for r in &rows {
            let id = r.get("ref_id").and_then(|v| v.as_str()).unwrap_or("");
            if id.is_empty() {
                continue;
            }
            if let Some(vec) = r.get("vector").and_then(|v| v.as_array()) {
                let f: Vec<f64> = vec.iter().filter_map(|x| x.as_f64()).collect();
                if !f.is_empty() {
                    concept_vector_index.insert(id.to_string(), f);
                }
            }
        }
    }

    let domain_maps = crate::db::domains::load_domain_maps_conn(conn)
        .unwrap_or_else(|_| json!({ "byStd": {}, "byId": {} }));

    // 每标准层级数据
    if let Some(arr) = state
        .annotated_standards
        .as_ref()
        .and_then(|v| v.as_array())
    {
        let mut new_stds: Vec<Value> = Vec::new();
        for std in arr {
            let mut s = std.clone();
            let std_id = s
                .get("standard_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !std_id.is_empty() {
                if let Ok(ch) = crate::db::ontology::get_standard_chapters_conn(conn, &std_id) {
                    s["chapters"] = ch;
                }
                if let Ok(co) = crate::db::ontology::get_clause_ontology_conn(conn, &std_id) {
                    s["clauseOnto"] = co;
                }
                if let Ok(cr) = crate::db::ontology::get_clause_relations_conn(conn, &std_id) {
                    s["clauseRefs"] = cr;
                }
            }
            new_stds.push(s);
        }
        state.annotated_standards = Some(json!(new_stds));
    }

    // 报告本体（ontologyEntries / itemOnto）
    if let Some(report) = state.annotated_report.as_ref() {
        let mut r = report.clone();
        let report_id = r
            .get("report_id")
            .or_else(|| r.get("report_no"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !report_id.is_empty() {
            if let Ok(entries) = crate::db::ontology::get_report_ontology_conn(conn, &report_id) {
                r["ontologyEntries"] = json!(entries);
            }
            if let Ok(item_onto) = crate::db::ontology::get_item_ontology_conn(conn, &report_id) {
                r["itemOnto"] = item_onto;
            }
        }
        state.annotated_report = Some(r);
    }

    MatchingContext {
        ontology_snapshot,
        concept_vector_index,
        domain_maps,
    }
}

/// 流水线主体（阻塞线程执行）：输入加载 → resume 判定 → ③ 匹配 →（matching_only 在此暂停）→ ④ 验证 → 会话组装 → 持久化。
/// 进度经 emitter（节流）披露；取消在阶段/标准边界检查；检查点每标准 + 阶段末写入。
///
/// mode（UI 重设计 §5.3 阶段 D：对齐两阶段）：
///   - `full`：匹配 + 验证一口气跑完（旧行为；phase=match_confirmed 的检查点跳过匹配直接验证）
///   - `matching_only`：只跑匹配，完成后 phase=match_confirmed 落检查点 + 部分会话持久化，
///     等前端「确认匹配」（confirm_match）后再以 full 模式续跑验证
pub fn run_pipeline_inner(
    db: &DbState,
    alignment_id: &str,
    cancel: &Arc<AtomicBool>,
    emitter: &Arc<ThrottledEmitter>,
    mode: &str,
) -> Result<(Value, bool), PipelineError> {
    let conn = db.lock();

    // 桌面规范（HIG：已删除对象不可再操作）：软删除会话原地保留检查点（撤销要能原样
    // 恢复），因此续跑入口必须显式拒绝，否则删除提示过期后仍能把已删会话重新跑起来。
    let soft_deleted: bool = conn
        .query_row(
            "SELECT deleted_at FROM sessions WHERE alignment_id = ?1",
            rusqlite::params![alignment_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .map(|v| v.is_some())
        .unwrap_or(false);
    if soft_deleted {
        return Err(PipelineError::Other(format!(
            "会话 {alignment_id} 已删除，无法续跑；如需恢复请在删除提示消失前撤销"
        )));
    }

    // 1. 输入加载 + I3 检查点（kind=alignment → 续跑；否则清残留从头跑）
    let mut state: PipelineState = {
        let inputs = inputs::load_session_inputs(&conn, alignment_id)?;
        match checkpoint::load_pipeline_state(&conn, alignment_id) {
            Some(cp) if cp.is_alignment() => cp,
            _ => {
                let _ = checkpoint::delete_pipeline_checkpoints(&conn, alignment_id);
                PipelineState::new_alignment(Value::Array(inputs.standards), inputs.report)
            }
        }
    };
    conn.execute(
        "UPDATE sessions SET status = ?1 WHERE alignment_id = ?2",
        rusqlite::params![STATUS_RUNNING, alignment_id],
    )
    .map_err(|e| PipelineError::Other(e.to_string()))?;
    // WP-38：流水线的起止都是对结论的改动（同一连接上写，非事务 —— 状态行本就独立于结论段）
    crate::db::audit::record_for_session(
        &conn,
        alignment_id,
        "pipeline_start",
        serde_json::json!({ "status": STATUS_RUNNING }),
    )
    .map_err(PipelineError::Other)?;

    // 2. resume 判定（trustCp）：
    //    a. 增量检查点（matchedStandardIds 为数组）→ 从下一标准续跑
    //    b. 旧式检查点（无 matchedStandardIds、mappings 非空）→ 视为全部标准已完成
    //    c. 中途检查点（mappings 空 + 无 matchedStandardIds）→ 不可信，清空从头重跑
    let has_incremental_cp = state
        .matched_standard_ids
        .as_ref()
        .map(|v| v.is_array())
        .unwrap_or(false);
    let legacy_complete = !has_incremental_cp
        && state
            .mappings
            .as_ref()
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false);
    let trust_cp = has_incremental_cp || legacy_complete;
    if !trust_cp {
        state.matched_chapters = None;
        state.verification = None;
        state.output = None;
        state.check_plans = None;
        state.mappings = None;
        state.unmatched = None;
        state.matched_standard_ids = None;
    }

    // 3. 加载匹配上下文（层级数据，best-effort 降级）+ LLM 设置
    let ctx = load_matching_context(&conn, &mut state);
    // P1-3 向量召回降级提示：concept 向量集合为空时向量路不可用（退化为 keyword + concept 路）。
    // 记 degraded_paths 供前端提示「本次未启用向量召回」—— 否则用户看到匹配质量下降却不知原因。
    if ctx.concept_vector_index.is_empty() {
        state
            .extra
            .insert("degraded_paths".to_string(), json!(["vector"]));
    }
    let settings = crate::import::llm::load_settings(&conn).map_err(PipelineError::Other)?;

    // 4. ③ 匹配
    emitter.emit(json!({ "stage": "match", "label": "匹配", "status": "running" }));
    check_cancel(cancel)?;
    let matched_count = state
        .matched_standard_ids
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let total_standards = state
        .annotated_standards
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    // 阶段 D：matching_only 启动 ⇒ 检查点标记 twoStage（崩溃续跑时保持「匹配后暂停等确认」语义；
    // 旧 full 模式检查点无此标记，行为不变）
    if mode == MODE_MATCHING_ONLY {
        state.extra.insert("twoStage".to_string(), json!(true));
    }
    let two_stage = state
        .extra
        .get("twoStage")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // 阶段 D：phase=match_confirmed（用户已确认匹配 / 旧检查点已有 mappings）→ 跳过匹配直接验证。
    // 与 resume 判定注释 b「旧式检查点（mappings 非空）→ 视为全部标准已完成」的意图对齐。
    let phase_confirmed = state.infer_phase() == super::state::PHASE_MATCH_CONFIRMED;
    let matching_skipped = trust_cp && (phase_confirmed || matched_count >= total_standards);
    if matching_skipped {
        let detail = if phase_confirmed {
            "匹配（已确认/已恢复）"
        } else {
            "匹配（已恢复）"
        };
        emitter.emit(json!({ "stage": "match", "status": "done", "detail": detail }));
    } else {
        let (mappings, unmatched, _plans) = run_stage_matching(
            &conn,
            &settings,
            &mut state,
            Some(alignment_id),
            &ctx.ontology_snapshot,
            &ctx.concept_vector_index,
            &ctx.domain_maps,
            cancel,
        )?;
        state.mappings = Some(json!(mappings));
        state.unmatched = Some(unmatched);
    }
    // 匹配完成：披露映射 + 未匹配项（部分矩阵，灰色灯）
    let mappings = state.mappings.as_ref().cloned().unwrap_or(json!([]));
    let unmatched = state.unmatched.as_ref().cloned().unwrap_or(json!({}));
    let standards: Vec<Value> = state
        .annotated_standards
        .as_ref()
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mappings_arr = mappings.as_array().cloned().unwrap_or_default();
    let partial = super::matrix::build_partial_matrix(&mappings_arr, &unmatched, &standards);
    emitter.emit(json!({ "mappings": mappings, "unmatched": unmatched, "partialMatrix": partial }));
    emitter.flush();

    // 4b. 阶段 D 暂停点：matching_only 模式到此为止 —— 落 phase=match_confirmed 检查点
    //     + 部分会话持久化（映射 + 未匹配项），等前端「确认匹配」后以 full 模式续跑验证。
    //     twoStage 检查点（崩溃续跑）本次若重跑了匹配，同样在此暂停（保持两阶段语义）；
    //     匹配被跳过（已确认/已完成）则直接进验证（「恢复 = 继续检验」）。
    if mode == MODE_MATCHING_ONLY || (two_stage && !matching_skipped) {
        state.phase = Some(super::state::PHASE_MATCH_CONFIRMED.to_string());
        checkpoint::save_pipeline_state(&conn, alignment_id, &state)
            .map_err(PipelineError::Other)?;
        let session_result = build_session_result(&state, alignment_id);
        crate::db::sessions::persist_pipeline_result(&conn, alignment_id, &session_result)
            .map_err(PipelineError::Other)?;
        return Ok((session_result, true));
    }

    // 5. ④ 验证（阶段 D：phase 推进 verifying；中断后续跑可跳过已完成的验证）
    state.phase = Some(super::state::PHASE_VERIFYING.to_string());
    checkpoint::save_pipeline_state(&conn, alignment_id, &state).map_err(PipelineError::Other)?;
    emitter.emit(json!({ "stage": "verify", "label": "检测项目执行", "status": "running" }));
    check_cancel(cancel)?;
    {
        let mut on_live = |(matrix, checks): (Vec<Value>, Vec<Value>)| {
            emitter.emit(json!({ "partialMatrix": matrix, "verification": { "report_to_standard": { "checks": checks } } }));
        };
        run_stage_verification(
            &conn,
            &settings,
            &mut state,
            Some(alignment_id),
            cancel,
            Some(&mut on_live),
        )?;
    }
    // 验证完成：披露完整矩阵 + 总结 + 检验方案
    emitter.emit(json!({
        "verification": state.verification.clone().unwrap_or(Value::Null),
        "output": state.output.clone().unwrap_or(Value::Null),
        "check_plans": state.check_plans.clone().unwrap_or(json!([]))
    }));
    emitter.flush();

    // 6. 组装会话结果 + 持久化（阶段 D：phase=done 落最终检查点，续跑时整段跳过）
    state.phase = Some(super::state::PHASE_DONE.to_string());
    checkpoint::save_pipeline_state(&conn, alignment_id, &state).map_err(PipelineError::Other)?;
    let session_result = build_session_result(&state, alignment_id);
    crate::db::sessions::persist_pipeline_result(&conn, alignment_id, &session_result)
        .map_err(PipelineError::Other)?;
    Ok((session_result, false))
}

/// 运行对齐流水线（后台化：窗口关闭不中断；进度经 alignment://progress 事件披露）
///
/// 完整流水线：输入加载（DB）→ I3 检查点 resume 判定 → ③ 匹配 → ④ 验证 → 会话组装 → 持久化。
/// 返回结构化结果 `{ status, session?, error? }`（status ∈ completed/cancelled/failed/awaiting_confirm）；
/// DB 终态 + 失败诊断在本命令内写入（前端无需重复）。
/// get_alignment_phase 核心逻辑（conn 版，测试可直接调用）
pub fn get_alignment_phase_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
) -> Result<Value, String> {
    match checkpoint::load_pipeline_state(conn, alignment_id) {
        Some(state) if state.is_alignment() => Ok(json!({
            "phase": state.infer_phase(),
            "match_confirmed_at": state.match_confirmed_at,
        })),
        _ => Ok(json!({ "phase": null, "match_confirmed_at": null })),
    }
}

pub fn confirm_match_impl(
    conn: &rusqlite::Connection,
    alignment_id: &str,
) -> Result<Value, String> {
    let state = checkpoint::load_pipeline_state(conn, alignment_id)
        .ok_or_else(|| "未找到流水线检查点（无法确认匹配）".to_string())?;
    if !state.is_alignment() {
        return Err("检查点类型不是对齐流水线".to_string());
    }
    let phase = state.infer_phase();
    if phase != super::state::PHASE_MATCH_CONFIRMED {
        return Err(format!(
            "当前阶段为 {phase}，只有匹配完成（match_confirmed）后才能确认"
        ));
    }
    let now = chrono::Utc::now().to_rfc3339();
    let mappings_count = state
        .mappings
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let unmatched_count = state
        .unmatched
        .as_ref()
        .and_then(|u| u.get("standard_clauses_without_match"))
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let confirmed_count = state
        .mappings
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter(|m| {
                    m.get("review")
                        .and_then(|r| r.get("status"))
                        .and_then(|s| s.as_str())
                        == Some("confirmed")
                })
                .count()
        })
        .unwrap_or(0);

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    // 1. 检查点写确认时间戳（phase 保持 match_confirmed，续跑时跳过匹配）
    let mut updated = state.clone();
    updated.match_confirmed_at = Some(now.clone());
    checkpoint::save_pipeline_state(&tx, alignment_id, &updated).map_err(|e| e.to_string())?;
    // 2. 审计留痕（谁 / 何时 / 确认了什么）
    crate::db::audit::record_for_session(
        &tx,
        alignment_id,
        "match_confirmed",
        json!({
            "confirmed_at": now,
            "mappings": mappings_count,
            "unmatched_clauses": unmatched_count,
            "confirmed_mappings": confirmed_count,
        }),
    )?;
    // 3. 会话状态 → awaiting_confirm（与 update_session_status 同构：状态 + 审计同事务）
    tx.execute(
        "UPDATE sessions SET status = ?1 WHERE alignment_id = ?2",
        rusqlite::params![STATUS_AWAITING_CONFIRM, alignment_id],
    )
    .map_err(|e| e.to_string())?;
    crate::db::audit::record_for_session(
        &tx,
        alignment_id,
        "session_status",
        json!({ "status": STATUS_AWAITING_CONFIRM }),
    )?;
    tx.commit().map_err(|e| e.to_string())?;

    Ok(json!({
        "phase": super::state::PHASE_MATCH_CONFIRMED,
        "match_confirmed_at": now,
        "mappings": mappings_count,
        "unmatched_clauses": unmatched_count,
        "confirmed_mappings": confirmed_count,
    }))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/alignment/pipeline.rs → impl）----
pub fn cancel_alignment_impl(
    _db: &crate::db::DbState,
    _alignment_id: String,
) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alignment::state as pstate;
    use serde_json::json;

    /// 取消注册表：register → cancel → 标志可见；remove 后 cancel 无效
    #[test]
    fn cancel_registry_lifecycle() {
        let reg = AlignmentRunRegistry::default();
        let flag = reg.register("a1");
        assert!(!flag.load(Ordering::SeqCst));
        reg.cancel("a1");
        assert!(flag.load(Ordering::SeqCst));
        assert!(check_cancel(&flag).is_err());
        assert!(check_cancel(&flag).unwrap_err().is_cancelled());

        reg.remove("a1");
        reg.cancel("a1"); // 已移除 → no-op
        let fresh = reg.register("a1");
        assert!(!fresh.load(Ordering::SeqCst), "重新注册后标志复位");
    }

    /// 未取消时 check_cancel 通过
    #[test]
    fn check_cancel_passes_when_not_cancelled() {
        let flag = Arc::new(AtomicBool::new(false));
        assert!(check_cancel(&flag).is_ok());
    }

    /// 阶段 D 测试库：完整迁移 + 一个 running 会话
    fn phase_test_db() -> (rusqlite::Connection, String) {
        use crate::db::schema::migrate;
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES ('a1','r1','running')",
            [],
        )
        .unwrap();
        (conn, "a1".to_string())
    }

    /// confirm_match：无检查点 → 报错（不 panic）
    #[test]
    fn confirm_match_requires_checkpoint() {
        let (conn, id) = phase_test_db();
        let err = confirm_match_impl(&conn, &id).unwrap_err();
        assert!(err.contains("未找到流水线检查点"), "{err}");
    }

    /// confirm_match：phase=matching（无 mappings）→ 拒绝确认
    #[test]
    fn confirm_match_rejects_matching_phase() {
        let (conn, id) = phase_test_db();
        let st = PipelineState::new_alignment(json!([{"standard_id": "s1"}]), json!({}));
        checkpoint::save_pipeline_state(&conn, &id, &st).unwrap();
        let err = confirm_match_impl(&conn, &id).unwrap_err();
        assert!(err.contains("matching"), "{err}");
    }

    /// confirm_match：phase=match_confirmed → 写确认时间戳 + 审计 + 状态 awaiting_confirm
    #[test]
    fn confirm_match_writes_trace_and_status() {
        let (conn, id) = phase_test_db();
        let mut st = PipelineState::new_alignment(json!([{"standard_id": "s1"}]), json!({}));
        st.mappings = Some(json!([
            {"standard_ref": {"standard_id": "s1", "clause_id": "4.1"}, "report_ref": {"item_id": "i1"}, "review": {"status": "confirmed"}},
            {"standard_ref": {"standard_id": "s1", "clause_id": "4.2"}, "report_ref": {"item_id": "i2"}}
        ]));
        st.unmatched = Some(json!({"standard_clauses_without_match": [{"clause_id": "5.1"}]}));
        checkpoint::save_pipeline_state(&conn, &id, &st).unwrap();

        let res = confirm_match_impl(&conn, &id).unwrap();
        assert_eq!(res["phase"], "match_confirmed");
        assert_eq!(res["mappings"], 2);
        assert_eq!(res["unmatched_clauses"], 1);
        assert_eq!(res["confirmed_mappings"], 1);
        assert!(!res["match_confirmed_at"].as_str().unwrap().is_empty());

        // 检查点：match_confirmed_at 已写入，phase 保持 match_confirmed
        let loaded = checkpoint::load_pipeline_state(&conn, &id).unwrap();
        assert_eq!(
            loaded.match_confirmed_at.as_deref(),
            res["match_confirmed_at"].as_str()
        );
        assert_eq!(loaded.infer_phase(), pstate::PHASE_MATCH_CONFIRMED);

        // 会话状态 → awaiting_confirm
        let status: String = conn
            .query_row(
                "SELECT status FROM sessions WHERE alignment_id='a1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, STATUS_AWAITING_CONFIRM);

        // 审计留痕：match_confirmed + session_status 各一条
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE entity='sessions' AND entity_id='a1' AND action='match_confirmed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    /// get_alignment_phase：无检查点 → null；有检查点 → 推断阶段
    #[test]
    fn get_alignment_phase_reads_or_null() {
        let (conn, id) = phase_test_db();
        let v = get_alignment_phase_impl(&conn, &id).unwrap();
        assert!(v["phase"].is_null());

        let mut st = PipelineState::new_alignment(json!([]), json!({}));
        st.phase = Some(pstate::PHASE_MATCH_CONFIRMED.to_string());
        checkpoint::save_pipeline_state(&conn, &id, &st).unwrap();
        let v = get_alignment_phase_impl(&conn, &id).unwrap();
        assert_eq!(v["phase"], "match_confirmed");
    }
    /// load_matching_context：本体快照 + 领域映射 + 标准层级数据 加载（best-effort）
    #[test]
    fn load_matching_context_loads_data() {
        use crate::db::schema::migrate;
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        // 本体概念
        conn.execute(
            "INSERT INTO ontology_concepts (id, name, aliases, parent_id, kind, source, description, version) VALUES ('c1','变压器','[]',NULL,'concept','test','',1)",
            [],
        )
        .unwrap();
        // 领域 + 标准绑定
        conn.execute("INSERT INTO standards (standard_id, standard_no, standard_name) VALUES ('s1','GB/T 1','标准1')", []).unwrap();
        conn.execute("INSERT INTO domains (id, name) VALUES ('d1','变电')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO standard_domains (standard_id, domain_id) VALUES ('s1','d1')",
            [],
        )
        .unwrap();
        // 标准章节
        conn.execute(
            "INSERT INTO standard_chapters (standard_id, chapter_id, title, scope, scope_source, level, seq, clause_count, testable_count, is_testable, test_mode) VALUES ('s1','4','试验','变压器','declared',1,4,3,2,1,'type_test')",
            [],
        )
        .unwrap();
        // 报告本体
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1','R1')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO report_ontology (report_id, concept_id, property_value) VALUES ('r1','c1','')", []).unwrap();

        let mut state = PipelineState::new_alignment(
            json!([{"standard_id": "s1", "standard_no": "GB/T 1"}]),
            json!({"report_id": "r1", "report_no": "R1"}),
        );
        let ctx = load_matching_context(&conn, &mut state);

        // 本体快照含概念
        assert_eq!(
            ctx.ontology_snapshot["concepts"].as_array().unwrap().len(),
            1
        );
        assert_eq!(ctx.ontology_snapshot["concepts"][0]["name"], "变压器");
        // 领域映射
        assert_eq!(ctx.domain_maps["byId"]["d1"], "变电");
        assert_eq!(ctx.domain_maps["byStd"]["s1"][0], "d1");
        // 标准层级数据已补全
        let stds = state
            .annotated_standards
            .as_ref()
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(stds[0]["chapters"].as_array().unwrap().len(), 1);
        assert_eq!(stds[0]["chapters"][0]["chapterId"], "4");
        // 报告本体已补全
        let report = state.annotated_report.as_ref().unwrap();
        assert_eq!(report["ontologyEntries"].as_array().unwrap().len(), 1);
    }

    /// WP-05 整跑确定性核验（开发工具，`REMEDIATION_PLAN.md` §3.1 WP-05 ⑨ 的验收动作）：
    /// 对真实库以同一报告 + 同一组标准连跑 3 次**生产流水线**（`run_pipeline_inner`，
    /// 与 `run_alignment` 命令同一执行体），再经 `compare_matrix_determinism_impl`
    /// 对比 `matrix_rows` 是否逐行一致。
    ///
    /// 用法：
    ///   TRACELINK_DB="$HOME/.TraceLink/tracelink.db" \
    ///   cargo test --lib full_run_determinism_three_runs -- --ignored --nocapture
    ///
    /// 前置：真实报告 + 标准已入库、settings 表所配 LLM 端点可用；3 连跑需数十分钟
    /// （数十次判定调用）。未设 `TRACELINK_DB` 时跳过（与 `migrate_real_db` 同一惯例）。
    ///
    /// 诚实声明（R-I8）：`consistent=true` 只证明「这 3 次落库的矩阵逐行一致」（整跑核验
    /// 的对比步骤），不是「结论可复现」的自动证明；核验结论绑定当次 settings 的模型 +
    /// 端点（归因五列随会话落库，跑完打印留证）。不一致时本测试失败并打印差异明细，
    /// WP-39 哈希链上线须继续等。
    #[test]
    #[ignore]
    fn full_run_determinism_three_runs() {
        let db_path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB，跳过整跑确定性核验");
                return;
            }
        };
        let conn = rusqlite::Connection::open(&db_path)
            .unwrap_or_else(|e| panic!("无法打开真实库 {db_path}: {e}"));
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .unwrap();

        // 输入：库内报告（多份时取最早一份并打印）× 全部标准
        let report_id: String = conn
            .query_row(
                "SELECT report_id FROM reports ORDER BY created_at LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or_else(|e| panic!("库内无报告，无法整跑核验: {e}"));
        let standard_ids: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT standard_id FROM standards ORDER BY standard_id")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert!(!standard_ids.is_empty(), "库内无标准，无法整跑核验");
        eprintln!("[整跑核验] DB={db_path} report={report_id} standards={standard_ids:?}");

        // 生产 run_alignment 在 tauri::async_runtime::spawn_blocking（tokio runtime）里跑
        // 流水线，节流定时器（ThrottledEmitter 的 tokio::spawn）依赖 runtime；
        // 这里用多线程 runtime + spawn_blocking 复刻同一形状（block_on 只阻塞测试线程，
        // runtime 工作线程照常跑定时器）。
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let db = Arc::new(DbState {
            conn: Arc::new(Mutex::new(conn)),
        });
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut alignment_ids = Vec::new();

        for i in 1..=3u32 {
            let alignment_id = format!("det-{ts}-{i}");
            eprintln!("[整跑核验] {i}/3 创建会话 {alignment_id}，跑完整流水线…");
            {
                let conn = db.lock();
                conn.execute(
                    "INSERT INTO sessions (alignment_id, report_id, status) VALUES (?1, ?2, 'running')",
                    rusqlite::params![alignment_id, report_id],
                )
                .unwrap();
                for sid in &standard_ids {
                    conn.execute(
                        "INSERT OR IGNORE INTO session_standards (alignment_id, standard_id) VALUES (?1, ?2)",
                        rusqlite::params![alignment_id, sid],
                    )
                    .unwrap();
                }
            }
            let id_log = alignment_id.clone();
            let emitter = ThrottledEmitter::new(
                alignment_id.clone(),
                Arc::new(move |v: serde_json::Value| {
                    eprintln!("[整跑核验][{id_log}] {v}");
                }),
            );
            let cancel = Arc::new(AtomicBool::new(false));
            let started = std::time::Instant::now();
            let db_run = Arc::clone(&db);
            let id_run = alignment_id.clone();
            let emitter_run = Arc::clone(&emitter);
            let result = rt
                .block_on(rt.spawn_blocking(move || {
                    run_pipeline_inner(&db_run, &id_run, &cancel, &emitter_run, MODE_FULL)
                }))
                .unwrap_or_else(|e| panic!("第 {i} 次后台任务失败: {e}"));
            emitter.flush();
            match result {
                Ok((_, paused)) => {
                    assert!(
                        !paused,
                        "第 {i} 次意外暂停（awaiting_confirm），矩阵可能不完整"
                    );
                    // 与 run_alignment 命令收尾对齐：终态 + 审计同事务
                    // （本测试不经 Tauri 命令层，收尾在此复刻）
                    let conn = db.lock();
                    if let Ok(tx) = conn.unchecked_transaction() {
                        let _ = tx.execute(
                            "UPDATE sessions SET status = 'completed' WHERE alignment_id = ?1",
                            rusqlite::params![alignment_id],
                        );
                        let _ = crate::db::audit::record_for_session(
                            &tx,
                            &alignment_id,
                            "pipeline_final",
                            json!({ "status": "completed" }),
                        );
                        let _ = tx.commit();
                    }
                    eprintln!("[整跑核验] {i}/3 完成（{}s）", started.elapsed().as_secs());
                    alignment_ids.push(alignment_id);
                }
                Err(e) => panic!("第 {i} 次流水线失败: {e}"),
            }
        }
        // 对比 3 次落库的 matrix_rows 是否逐行一致
        let conn = db.lock();
        let report = crate::db::determinism::compare_matrix_determinism_impl(&conn, &alignment_ids)
            .unwrap_or_else(|e| panic!("对比失败: {e}"));
        eprintln!(
            "[整跑核验] 对比结果: consistent={} same_row_count={} 差异行数={} 矩阵行数={}",
            report.consistent,
            report.same_row_count,
            report.differences.len(),
            report.matrices.first().map(|m| m.rows.len()).unwrap_or(0)
        );
        if let Ok(json_text) = serde_json::to_string_pretty(&report) {
            eprintln!("[整跑核验] 完整报告:\n{json_text}");
        }
        // 归因五列（核验结论绑定当次运行的模型 + 端点，留证）
        for id in &alignment_ids {
            let attr: String = conn
                .query_row(
                    "SELECT COALESCE(llm_model,'?') || ' temp=' || COALESCE(llm_temperature,'?')
                         || ' seed=' || COALESCE(llm_seed,'?')
                         || ' prompt=' || COALESCE(prompt_version,'?')
                         || ' endpoint=' || COALESCE(llm_endpoint_class,'?')
                     FROM sessions WHERE alignment_id = ?1",
                    rusqlite::params![id],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            eprintln!("[整跑核验] {id} 归因: {attr}");
        }
        assert!(
            report.consistent,
            "3 次整跑 matrix_rows 未逐行一致：见上方 differences 明细；WP-39 哈希链上线须继续等"
        );
    }
}
