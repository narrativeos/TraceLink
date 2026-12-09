// ============================================================================/
// alignment/pipeline.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, State};
use trace_core::alignment::pipeline::{
    confirm_match_impl, get_alignment_phase_impl, run_pipeline_inner, AlignmentRunRegistry,
    PipelineError, MODE_FULL, MODE_MATCHING_ONLY, SETTING_LAST_ALIGNMENT_ERROR,
    STATUS_AWAITING_CONFIRM, STATUS_CANCELLED, STATUS_COMPLETED, STATUS_FAILED,
};
use trace_core::alignment::progress::AlignmentProgressState;
use trace_core::db::DbState;

#[tauri::command]
pub fn cancel_alignment(
    runs: State<'_, AlignmentRunRegistry>,
    alignment_id: String,
) -> Result<(), String> {
    runs.cancel(&alignment_id);
    Ok(())
}

#[tauri::command]
pub async fn run_alignment(
    app: AppHandle,
    runs: State<'_, AlignmentRunRegistry>,
    progress: State<'_, AlignmentProgressState>,
    alignment_id: String,
    mode: Option<String>,
) -> Result<Value, String> {
    let mode = mode.as_deref().unwrap_or(MODE_FULL);
    if mode != MODE_FULL && mode != MODE_MATCHING_ONLY {
        return Err(format!("未知流水线模式: {mode}（支持 full / matching_only）"));
    }
    let cancel = runs.register(&alignment_id);
    let emitter = progress.get_or_create(crate::sink::sink(&app), &alignment_id);

    // 后台化（关窗不中断）：整条流水线在阻塞线程执行（LLM 同步调用不阻塞 async runtime）
    let app_bg = app.clone();
    let emitter_bg = emitter.clone();
    let alignment_id_bg = alignment_id.clone();
    let mode_bg = mode.to_string();
    let result: Result<(Value, bool), PipelineError> =
        match tauri::async_runtime::spawn_blocking(move || {
            let db = app_bg.state::<DbState>();
            run_pipeline_inner(&db, &alignment_id_bg, &cancel, &emitter_bg, &mode_bg)
        })
        .await
        {
            Ok(inner) => inner,
            Err(e) => Err(PipelineError::Other(format!("后台任务失败: {e}"))),
        };

    // 终态 + 收尾（等价前端 alignmentLifecycle finally）
    // 两阶段暂停（matching_only / twoStage 续跑重跑匹配）成功 ⇒ awaiting_confirm
    // （非终态：等人工确认后 full 模式续跑验证）
    let final_status = match &result {
        Ok((_, paused)) if *paused => STATUS_AWAITING_CONFIRM,
        Ok(_) => STATUS_COMPLETED,
        Err(PipelineError::Cancelled) => STATUS_CANCELLED,
        Err(PipelineError::Other(_)) => STATUS_FAILED,
    };
    {
        let db = app.state::<DbState>();
        let guard = db.lock();
        // WP-38：终态与审计同事务。收尾沿用「失败不阻断结果披露」的原有取舍（全部 let _ ），
        // 但只在状态行确实改写成功后才记事件 —— 否则会留下一条声称改过状态的假审计。
        if let Ok(tx) = guard.unchecked_transaction() {
            if tx
                .execute(
                    "UPDATE sessions SET status = ?1 WHERE alignment_id = ?2",
                    rusqlite::params![final_status, alignment_id],
                )
                .is_ok()
            {
                let _ = trace_core::db::audit::record_for_session(
                    &tx,
                    &alignment_id,
                    "pipeline_final",
                    json!({ "status": final_status }),
                );
            }
            let _ = tx.commit();
        }
        if let Err(PipelineError::Other(msg)) = &result {
            // 失败诊断（与前端 alignmentLifecycle 一致：写设置供 Header 展示）
            let _ = guard.execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                rusqlite::params![SETTING_LAST_ALIGNMENT_ERROR, msg],
            );
        }
    }
    emitter.flush();
    progress.close(&alignment_id);
    runs.remove(&alignment_id);

    // 结构化返回（前端据此区分 完成/取消/失败；DB 终态 + 诊断已在上方写入）：
    //   { status: "completed"|"cancelled"|"failed"|"awaiting_confirm", session?: Value, error?: string }
    match result {
        Ok((v, _)) => Ok(json!({ "status": final_status, "session": v })),
        Err(e) => Ok(json!({ "status": final_status, "error": e.to_string() })),
    }
}

#[tauri::command]
pub fn confirm_match(db: State<'_, DbState>, alignment_id: String) -> Result<Value, String> {
    let guard = db.lock();
    confirm_match_impl(&guard, &alignment_id)
}

#[tauri::command]
pub fn get_alignment_phase(db: State<'_, DbState>, alignment_id: String) -> Result<Value, String> {
    let guard = db.lock();
    get_alignment_phase_impl(&guard, &alignment_id)
}
