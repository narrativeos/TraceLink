// ============================================================================/
// alignment/progress.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::Value;
use tauri::AppHandle;
use tauri::State;
use trace_core::alignment::progress::AlignmentProgressState;
#[tauri::command]
pub async fn emit_alignment_progress(
    app: AppHandle,
    state: State<'_, AlignmentProgressState>,
    alignment_id: String,
    payload: Option<Value>,
    flush: Option<bool>,
) -> Result<(), String> {
    let emitter = state.get_or_create(crate::sink::sink(&app), &alignment_id);
    if let Some(p) = payload {
        emitter.emit(p);
    }
    if flush.unwrap_or(false) {
        emitter.flush();
    }
    Ok(())
}

/// 关闭会话进度通道（流水线结束/失败/取消后调用；清理 Rust 侧节流条目）
#[tauri::command]
pub async fn close_alignment_progress(
    state: State<'_, AlignmentProgressState>,
    alignment_id: String,
) -> Result<(), String> {
    state.close(&alignment_id);
    Ok(())
}
