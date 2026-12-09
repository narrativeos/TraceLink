// ============================================================================/
// import/ontology_mine.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::{AppHandle, State};
use trace_core::db::DbState;
use trace_core::import::ontology_mine::*;

#[tauri::command]
pub fn mine_ontology_edges(app: AppHandle, state: State<DbState>) -> Result<MineReport, String> {
    let mut conn = state.lock();
    let report = mine_ontology_edges_impl(&mut conn, true)?;
    // ★ 统一事件：发图变更事件（前端图对话框实时刷新）
    let new_edges = report.equal_alias + report.equal_embed + report.related_cooccur;
    if new_edges > 0 {
        let summary = format!("手动挖掘: 新增 {} 边", new_edges);
        trace_core::import::ontology_event::emit_ontology_change(
            crate::sink::sink(&app).as_ref(),
            "mine",
            report.changed_node_ids.clone(),
            new_edges,
            &summary,
        );
    }
    Ok(report)
}
